# 通信协议与 JSON-RPC 2.0 规范

> **文档状态**：已同步至 `v0.2.6`（`fix/audit-hardening`）`okm-protocol` 与 `okm-hook-runtime` 实际实现。

---

## 1. 传输层与帧格式

- **Windows 主通道**：Named Pipe（`\\.\pipe\okm.<pid>.<nonce>`），由 `okm-core` 创建带当前用户 SID DACL 的服务端实例。
- **JS Agent 通道**：`ws://127.0.0.1:<port>?token=<nonce>`，供 MV/MZ、TyranoScript 等无法直接调用 Win32 Pipe 的浏览器/Node 运行时使用。
- **二进制帧格式**：

```text
+-------------------+---------------------------------------------+
| Length (4 bytes)  | Payload (UTF-8 JSON-RPC 2.0)                |
| uint32_le         | Length bytes (上限 16 MiB)                  |
+-------------------+---------------------------------------------+
```

- **I/O 生命周期与安全**：`okm-hook-runtime` 的 `pipe_client.rs` 使用独立的堆分配 `OVERLAPPED` 缓冲区与完成事件句柄，避免取消或超时后的栈内存 UAF；`SessionManager::call` 对出站投递与响应接收共享同一超时截止时间。

---

## 2. `okm-hook-runtime` C ABI（`okm_runtime.h`）

供 C++20 Hook DLL 与脚本桥接调用的核心导出函数：

- `okm_rt_connect(pipe_name, pid, nonce)`：连接 Named Pipe 并启动读写线程；连接保活与探活由宿主按需发送 `session.ping` 驱动。
- `okm_rt_disconnect()`：发送关闭信号、取消挂起 I/O 并等待工作线程安全退出。
- `okm_rt_send_event(method, params_json)`：向宿主推送 JSON-RPC Notification（如 `session.ready`、`translation.capture`、`log`）。
- `okm_rt_poll_request(...)` / `okm_rt_send_response(...)`：拉取宿主下发的 RPC 请求并在引擎主线程或桥接线程回传结果。

---

## 3. 能力协商（Capabilities）

Hook 就绪后发送 `session.ready`，携带 `engineId`、`engineVersion`、`gameTitle` 与 `capabilities` 数组。前端按能力位动态渲染对应面板：

| 能力 ID | 含义 | 主要支持引擎 |
| :--- | :--- | :--- |
| `currency` | 主货币读取与修改 | MV/MZ、RGSS、WOLF、SRPG |
| `inventory.items` / `weapons` / `armors` | 道具/武器/防具列表、数量修改与全解锁 | MV/MZ、RGSS、SRPG |
| `actors.list` / `skills` / `states` / `equip` | 角色属性、技能、状态、装备修改 | MV/MZ、RGSS、SRPG |
| `switches` / `variables` | 全局开关与变量（支持分页查询 `offset`/`limit`） | MV/MZ、RGSS、WOLF、SRPG |
| `selfSwitches` | 事件独立开关读取与修改 | MV/MZ、RGSS |
| `wolfDb` | WOLF 系统库 / 用户库 / 可变数据库读写 | WOLF RPG |
| `locks` | 引擎帧内数值锁定（`exact` / `min` / `max`） | MV/MZ、RGSS、WOLF、Ren'Py、Tyrano、KRKR、SRPG |
| `battle.godMode` / `instantWin` / `noEncounter` / `enemies` | 战斗无敌、秒杀/胜利、不遇敌与敌方属性 | MV/MZ、RGSS、WOLF |
| `script.eval` / `store.*` / `translation.*` | 脚本求值、剧情变量读写与实时文本捕获/词典下发 | MV/MZ、RGSS、Tyrano、Ren'Py、SRPG（KRKR/WOLF 翻译暂不支持） |

---

## 4. 核心 JSON-RPC 2.0 方法

### 4.1 生命周期与全局状态
- `session.ping`：探活并返回运行时间与当前状态。
- `session.ready`（Notify）：上报 `engineId`、`engineVersion`、`gameTitle`、`capabilities`。
- `state.overview`：获取金钱、地图名、战斗状态与激活锁数量。
- `currency.set`：`{ "value": number }`。

### 4.2 背包与角色（`inventory.*` / `actors.*`）
- `inventory.list` / `inventory.set` / `inventory.unlockAll`
- `actors.list` / `actors.getDetail` / `actors.patch` / `actors.setSkill` / `actors.setState`

### 4.3 开关、变量与 WOLF 数据库
- `switches.list` / `variables.list`：`{ "offset": 1, "limit": 200, "query": "" }` → `{ "total": number, "entries": [...] }`
- `switches.set` / `variables.set` / `selfSwitches.list` / `selfSwitches.set`
- `wolfDb.listTables` / `wolfDb.queryRows` / `wolfDb.setCell`

### 4.4 数值锁定、战斗与翻译通道
- `lock.set` / `lock.remove` / `lock.list`
- `battle.setFlags` / `battle.action` / `battle.enemies.list` / `battle.enemies.patch`
- `translation.pushDict` / `translation.setMode` / `translation.capture`（Notify）

---

## 5. 错误码约定

除 JSON-RPC 2.0 标准错误码（`-32600`..`-32603`）外，领域错误码范围为 `-32001`..`-32008`：
- `-32001` `ERR_ENGINE_NOT_READY`：引擎对象尚未实例化
- `-32002` `ERR_UNSUPPORTED_CAPABILITY`：当前引擎不支持该能力
- `-32003` `ERR_NOT_IN_BATTLE`：非战斗状态调用战斗接口
- `-32004` `ERR_INVALID_TARGET_ID`：目标 ID 或索引越界
- `-32005` `ERR_MAIN_THREAD_TIMEOUT`：等待游戏主线程执行超时
- `-32006` `ERR_SIGNATURE_NOT_FOUND`：WOLF AOB 特征码未命中
- `-32007` `ERR_CONFLICT_DETECTED`：检测到冲突文件或插件
- `-32008` `ERR_AUTH_FAILED`：本地通信 Token 校验失败
