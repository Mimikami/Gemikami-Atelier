# 引擎适配矩阵与实现规范

> **文档状态**：已同步至 `v0.2.6`（`fix/audit-hardening`）实际支持范围。

---

## 1. 运行时引擎支持矩阵

| 引擎 | ID | 运行时修改 | 文本提取与实时 AI | 核心实现机制 |
| :--- | :--- | :--- | :--- | :--- |
| **RPG Maker MV / MZ** | `rm-mvmz` | 完整支持 | 已开放 | `hook-mvmz`（MinHook 重定向脚本加载 + WebSocket CDP 桥接）注入 `mvmz-agent.js` |
| **RPG Maker XP / VX / VX Ace** | `rm-rgss` | 完整支持 | 已开放 | 无依赖 Rust `okm-hook-rgss` + Ruby C API 桥接（兼容 x86 `0x04` 与 x64 `0x08` `Qnil`） |
| **TyranoScript / Electron** | `tyrano-webshell` | 完整支持 | 已开放 | 复用 `hook-mvmz` 重定向管道并按源文件名分别缓存拼接后的脚本，注入 `tyrano-agent.js` |
| **Ren'Py (7.x / 8.x)** | `renpy` | 完整支持 | 已开放 | `hook-renpy` 定位 Python 2/3 DLL 载入 `renpy_agent.py`；写操作与锁通过主线程队列安全派发 |
| **SRPG Studio** | `srpg-studio` | 完整支持 | 已开放（加密包需运行时提取） | `hook-srpg` Hook `CoCreateInstance` 捕获 `IActiveScript` 并在 STA 主线程派发 `srpg-agent.js` |
| **WOLF RPG Editor (2.x / 3.x)** | `wolf-rpg` | 完整支持 | 暂不支持 | `hook-wolf` 加载外部 JSON AOB 特征码直连内存；支持日区兼容与 `Save_Gemikami` 存档隔离 |
| **KiriKiri 2 / KiriKiri Z** | `krkr` | 完整支持 | 暂不支持 | `hook-krkr` Hook `TVPGetFunctionExporter` 获取 TJS2 接口并注入 `krkr-agent.tjs` |

> **静态探测条目**：除上述 7 个已实现运行时修改的引擎外，`okm-core` 还可静态识别 RPG Maker 2000/2003、Unity（Mono / IL2CPP）、Unreal Engine、Godot 等 14 类引擎特征并在游戏库中标记提示（运行时注入暂不支持）。

---

## 2. 关键引擎技术细节

### 2.1 RPG Maker MV / MZ 与 TyranoScript（`hook-mvmz`）
- 使用 C++20 + MinHook 拦截文件读取与枚举，动态将 `mvmz-agent.js` 或 `tyrano-agent.js` 注入前端上下文。
- TyranoScript 多脚本加载路径按各自原始路径分别缓存拼接结果，`FindFirstFileExW` 保留原文件名，避免覆盖 `tyrano/libs.js` 等库文件。

### 2.2 RPG Maker XP / VX / VX Ace（`okm-hook-rgss`）
- 直接在纯 Rust 中实现 Ruby C API 绑定与主线程帧末轮询，无需额外 C++ DLL。
- `switches.list` 与 `variables.list` 支持 `offset`/`limit` 分页切片与关键字过滤。

### 2.3 Ren'Py（`hook-renpy` + `renpy_agent.py`）
- 兼容 Python 2.7（Ren'Py 7.x）与 Python 3.x（Ren'Py 8.x）。
- `store.set`、`store.delete`、`adv.control`、`script.eval`、`data.applyPatch`、`data.set`、`lock.set` 等写操作统一通过 `_MAIN_RPC_QUEUE` 投递至 Ren'Py 主线程执行，避免跨线程直接修改 `renpy.store` 引发竞态或回滚异常。

### 2.4 KiriKiri 2/Z 与 SRPG Studio（`hook-krkr` / `hook-srpg`）
- 主线程派发任务使用共享所有权 `TaskState`（`Pending` / `Running` / `Done` / `Cancelled`），超时取消时不会触发调用者栈变量悬垂引用。

### 2.5 WOLF RPG Editor（`hook-wolf`）
- 通过 `signatures/wolf/*.json` 外部特征码匹配主循环与数据库基址。
- 日区兼容 Hook 与存档隔离共享安全的 MinHook 初始化状态检查（兼容 `MH_ERROR_ALREADY_INITIALIZED`），二者可同时开启。
