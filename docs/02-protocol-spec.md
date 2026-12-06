# 02 - 通信协议与 C ABI 规范（Protocol Spec）

## 1. 传输层与帧格式

Gemikami Atelier 采用双通道、单语义的 **JSON-RPC 2.0** 协议，确保所有引擎适配器无论底层使用 Rust、C++20 还是注入的 JS 脚本，均使用完全一致的数据模型。

### 1.1 主通道：Named Pipe（Windows） / Unix Domain Socket（未来）
- **管道名称格式**：`\\.\pipe\Gemikami Atelier.<pid>.<nonce8>`（例：`\\.\pipe\Gemikami Atelier.14280.a9f3c21b`）。
- **帧封装（Length-Prefixed Framing）**：
  - 每条消息由 `4 字节无符号小端整数（uint32_le）` 长度头 + `N 字节 UTF-8 编码的 JSON 负载` 组成。
  - 单帧最大限制：`16 MiB`（防止超大数据库读取 OOM；超大数据分页拉取）。
- **并发与全双工**：宿主与 Hook 端各自维护独立的读循环与写队列；宿主发起 RPC 请求（含 `id`），Hook 端可随时主动推送通知（Notification，无 `id`，如 `session.ready`、`battle.state`）。

### 1.2 备用通道：本地 WebSocket（纯 WebView / 浏览器上下文）
- 仅在无法直接调用 Named Pipe 的沙箱环境（如独立 WebView2 / 浏览器调试模式）启用。
- **连接地址**：`ws://127.0.0.1:<port>/rpc`。
- **首帧鉴权握手**：连接建立后 3 秒内，客户端必须发送首帧：
  ```json
  {
    "jsonrpc": "2.0",
    "id": 1,
    "method": "auth.hello",
    "params": {
      "token": "<256-bit-hex-nonce>",
      "pid": 14280,
      "engineId": "rm-mvmz"
    }
  }
  ```
  鉴权失败或超时立即关闭连接（WebSocket Close Code `4001`）。

---

## 2. 统一原生运行时 C ABI（`okm-hook-runtime`）

为支持 Rust 与 C++20 混合编写各引擎 Hook DLL，公共通信层 `okm-hook-runtime` 编译为静态库/动态库，向各引擎 Hook 暴露如下稳定 C ABI（头文件 `okm_runtime.h`）：

```c
#ifndef OKM_RUNTIME_H
#define OKM_RUNTIME_H

#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct OkmRuntime OkmRuntime;

/// 引擎适配器收到宿主 RPC 请求时的回调
/// - req_id: JSON-RPC 请求 ID（原样回传）
/// - method: 方法名（UTF-8 null-terminated）
/// - params_json: 参数 JSON 字符串（可能为 "{}"）
/// - user_data: 初始化时传入的上下文指针
typedef void (*OkmRpcHandler)(
    int64_t req_id,
    const char* method,
    const char* params_json,
    void* user_data
);

/// 读取宿主通过共享内存写入的启动配置（JSON 字符串）
/// 返回 0 表示成功，写入 buf；buf_len 不足时返回所需字节数（负值）
int32_t okm_rt_read_boot_config(uint32_t pid, char* buf, size_t buf_len);

/// 初始化并连接宿主 Named Pipe（自动启动后台读写线程与心跳）
OkmRuntime* okm_rt_connect(
    const char* pipe_name,
    OkmRpcHandler handler,
    void* user_data
);

/// 向宿主发送 RPC 正常响应
int32_t okm_rt_reply_ok(OkmRuntime* rt, int64_t req_id, const char* result_json);

/// 向宿主发送 RPC 错误响应
int32_t okm_rt_reply_err(
    OkmRuntime* rt,
    int64_t req_id,
    int32_t code,
    const char* message,
    const char* data_json
);

/// 向宿主主动推送事件通知（如 session.ready / state.delta / log）
int32_t okm_rt_notify(OkmRuntime* rt, const char* method, const char* params_json);

/// 断开连接并释放运行时资源
void okm_rt_destroy(OkmRuntime* rt);

#ifdef __cplusplus
}
#endif

#endif // OKM_RUNTIME_H
```

---

## 3. 能力协商矩阵（Capability Negotiation）

Hook 注入成功并完成引擎初始化后，通过 `session.ready` 上报其 `capabilities` 字符串数组。前端界面严格按能力位动态渲染标签页与控件，避免对不支持的引擎暴露无效按钮。

### 3.1 v1 核心能力 ID（Phase 1 实现）

| 能力 ID | 含义 | 适用示例 |
| :--- | :--- | :--- |
| `currency` | 读取与修改金钱/主货币 | MV/MZ、RGSS、WOLF |
| `inventory.items` | 道具列表读取、数量修改、全物品解锁 | MV/MZ、RGSS |
| `inventory.weapons` | 武器列表读取与数量修改 | MV/MZ、RGSS |
| `inventory.armors` | 防具列表读取与数量修改 | MV/MZ、RGSS |
| `actors.list` | 队伍与角色列表、基础属性（HP/MP/TP/EXP/Lv/Params）读取与修改 | MV/MZ、RGSS |
| `actors.skills` | 角色技能学习/遗忘 | MV/MZ、RGSS |
| `actors.states` | 角色状态异常添加/清除 | MV/MZ、RGSS |
| `actors.equip` | 角色装备强制穿卸与解锁 | MV/MZ、RGSS |
| `switches` | 全局开关读取与切换（分页） | MV/MZ、RGSS |
| `variables` | 全局变量读取与修改（分页） | MV/MZ、RGSS |
| `selfSwitches` | 事件独立开关读取与修改 | MV/MZ、RGSS |
| `wolfDb` | WOLF RPG 系统库 / 用户库 / 可变数据库 / 公共变量读写 | WOLF RPG |
| `locks` | 引擎帧内数值锁定（`exact` / `min` / `max`） | MV/MZ、RGSS、WOLF |
| `battle.godMode` | 战斗无敌 / 免疫伤害 | MV/MZ、RGSS、WOLF |
| `battle.instantWin` | 战斗一键胜利 / 逃跑 / 战败 | MV/MZ、RGSS |
| `battle.noEncounter` | 屏蔽随机遇敌 | MV/MZ、RGSS |
| `battle.enemies` | 战斗中敌方单位列表与 HP/MP 修改 | MV/MZ、RGSS |

### 3.2 v2+ 预留能力槽位（协议保留，v1 不实现）

- `world.noclip`（穿墙）、`world.speed`（引擎变速）、`world.moveSpeed`（移动速度）、`world.teleport`（瞬移）
- `scene.control`（强制存档 / 打开菜单 / 回到标题 / 卡死救援）
- `save.backup`（自动存档备份与快照恢复）
- `debug.events`（事件小地图与解释器监控）
- `scripts.custom`（自定义脚本 REPL / 快捷键 Mod）
- `memory.scan`（通用内存数值搜索与冻结）

---

## 4. JSON-RPC 2.0 方法全集（v1）

### 4.1 生命周期与基础状态
| 方法 | 方向 | 说明 |
| :--- | :--- | :--- |
| `session.ping` | Host → Hook | 心跳探活，返回 `{ "uptimeMs": 12345, "inBattle": false }` |
| `session.ready` | Hook → Host (Notify) | 引擎桥接就绪，上报引擎版本、游戏标题与 `capabilities` |
| `state.overview` | Host → Hook | 获取当前快照：金钱、地图名、是否战斗中、当前激活锁数量 |
| `currency.set` | Host → Hook | 修改金钱：`{ "value": 999999 }` |

### 4.2 背包与图鉴（`inventory.*`）
- `inventory.list`：
  - 请求：`{ "kind": "item" | "weapon" | "armor", "offset": 0, "limit": 200, "ownedOnly": false, "query": "" }`
  - 响应：`{ "total": 420, "entries": [{ "id": 1, "name": "ポーション", "description": "...", "count": 5, "iconIndex": 176 }] }`
- `inventory.set`：
  - 请求：`{ "kind": "item" | "weapon" | "armor", "id": 1, "count": 99 }`
- `inventory.unlockAll`：
  - 请求：`{ "kind": "item" | "weapon" | "armor", "count": 99 }`

### 4.3 角色与队伍（`actors.*`）
- `actors.list`：返回角色摘要列表（`id`, `name`, `nickname`, `className`, `inParty`, `level`, `exp`, `hp`, `maxHp`, `mp`, `maxMp`, `tp`, `maxTp`, `params: number[]`）。
- `actors.getDetail`：请求 `{ "actorId": 1 }`，返回完整技能列表、当前状态（States）与装备槽信息。
- `actors.patch`：请求 `{ "actorId": 1, "hp": 9999, "mp": 999, "level": 50, "exp": 100000, "paramOffsets": { "2": 500 } }`。
- `actors.setSkill`：请求 `{ "actorId": 1, "skillId": 12, "learned": true }`。
- `actors.setState`：请求 `{ "actorId": 1, "stateId": 4, "active": false }`。

### 4.4 开关、变量与 WOLF 数据库
- `switches.list` / `variables.list`：
  - 请求：`{ "offset": 1, "limit": 200, "query": "" }`
  - 响应：`{ "total": 2000, "entries": [{ "id": 1, "name": "オープニング済", "value": true }] }`
- `switches.set`：`{ "id": 1, "value": true }`
- `variables.set`：`{ "id": 12, "value": 100 }`
- `selfSwitches.list`：`{ "mapId": 0 }`（`0` 表示当前地图）
- `selfSwitches.set`：`{ "mapId": 3, "eventId": 14, "key": "A", "value": true }`
- `wolfDb.listTables`：返回 WOLF 数据库元信息（`sys` / `user` / `cdata` / `vars` 及其表结构、记录数）。
- `wolfDb.queryRows`：`{ "dbKind": "user" | "cdata" | "sys" | "vars", "typeIndex": 0, "offset": 0, "limit": 100 }`
- `wolfDb.setCell`：`{ "dbKind": "cdata", "typeIndex": 0, "dataIndex": 1, "fieldIndex": 3, "value": 9999 }`

### 4.5 数值锁定（`locks`）
```ts
export interface LockRule {
  id: string;                 // UUID
  targetKind: "currency" | "actorStat" | "variable" | "switch" | "wolfCell";
  targetPath: Record<string, string | number>; // 如 { actorId: 1, stat: "hp" }
  mode: "exact" | "min" | "max";
  value: number | boolean;
  enabled: boolean;
}
```
- `lock.set`：新增或更新一条锁规则 `{ "rule": LockRule }`。
- `lock.remove`：移除锁规则 `{ "id": "..." }`。
- `lock.list`：返回当前生效的所有锁规则。

### 4.6 战斗辅助（`battle.*`）
- `battle.setFlags`：`{ "godMode": true, "noEncounter": true }`
- `battle.action`：`{ "action": "win" | "escape" | "lose" | "recoverParty" }`
- `battle.enemies.list`：返回当前战斗中敌方单位 `{ "index": 0, "enemyId": 12, "name": "スライム", "hp": 120, "maxHp": 120, "mp": 0, "maxMp": 0, "alive": true }`。
- `battle.enemies.patch`：`{ "index": 0, "hp": 1 }`（一击必杀前置或直接秒杀）。

---

## 5. 引擎主动事件通知（Notifications）

| 事件方法 | 触发时机 | 负载示例 |
| :--- | :--- | :--- |
| `session.ready` | Hook 初始化并绑定到游戏主循环后 | `{ "engineId": "rm-mvmz", "engineVersion": "MZ 1.8.0", "gameTitle": "...", "capabilities": ["currency", ...] }` |
| `battle.state` | 进入/退出战斗或敌方单位变化 | `{ "inBattle": true, "turn": 2 }` |
| `state.delta` | 关键状态变更（如切换地图、读档完成） | `{ "mapId": 5, "mapName": "王都" }` |
| `log` | Hook 内部诊断或告警信息 | `{ "level": "warn", "message": "Detected conflicting plugin: ..." }` |

---

## 6. 标准与领域错误码

除 JSON-RPC 2.0 标准错误码（`-32600`..`-32603`）外，定义 Gemikami Atelier 领域错误码：

| 错误码 | 名称 | 说明 |
| :--- | :--- | :--- |
| `-32001` | `ERR_ENGINE_NOT_READY` | 游戏尚在初始化或加载存档，引擎对象（如 `$gameParty`）尚未实例化 |
| `-32002` | `ERR_UNSUPPORTED_CAPABILITY` | 当前引擎适配器未声明该能力 |
| `-32003` | `ERR_NOT_IN_BATTLE` | 仅限战斗中调用的操作（如 `battle.action` / `battle.enemies.list`）在非战斗状态被调用 |
| `-32004` | `ERR_INVALID_TARGET_ID` | 指定的道具 ID、角色 ID、变量 ID 或 WOLF 数据库索引越界 |
| `-32005` | `ERR_MAIN_THREAD_TIMEOUT` | 等待游戏主线程安全点执行脚本/修改超时（可能游戏处于最小化或未响应） |
| `-32006` | `ERR_SIGNATURE_NOT_FOUND` | WOLF RPG 等原生引擎未能匹配到目标内存特征码，建议切换运行时模式或提交签名 |
| `-32007` | `ERR_CONFLICT_DETECTED` | 检测到冲突插件或文件被外部锁定 |
| `-32008` | `ERR_AUTH_FAILED` | WebSocket Token 或 LAN WebUI PIN 鉴权失败 |
