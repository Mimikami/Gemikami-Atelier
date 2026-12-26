# Gemikami Atelier（基米神工坊）系统架构设计

> **文档状态**：已同步至 `v0.3.5` 实际实现。

---

## 1. 总体架构

**Gemikami Atelier（基米神工坊）** 采用 **Tauri v2 + Rust 宿主核心 + C++20/Rust 原生注入器 + 引擎内 Agent** 的分层架构，将 UI 展示、会话管理、AI 翻译与底层游戏内存/脚本交互解耦：

```text
Vue 3 + TypeScript + Pinia + Tailwind v4（前端界面）
   │ Tauri v2 IPC（invoke / event）
   ▼
src-tauri（AppState / 启动器 / 实时翻译调度 / 解压任务调度）
   └── okm-core（引擎探测 / 游戏库 / 会话管理 / 术语表 / 文本提取 / AI 翻译 / 智能解压）
   │ 4 字节小端长度前缀 + JSON-RPC 2.0
   ├── Named Pipe：\\.\pipe\okm.<pid>.<nonce>（主通道）
   └── WebSocket：ws://127.0.0.1:<port>?token=<nonce>（V8 / WebView2 JS Agent 使用）
   ▼
okm-hook-runtime + 原生 Hook DLL（C++20 MinHook / okm-hook-rgss）+ 引擎内 Agent
   ▼
目标游戏进程（V8、Ruby、Python、IActiveScript、TJS2、WOLF 内存结构）
```

---

## 2. 仓库目录结构

```text
OpenKamiMod/
├── crates/
│   ├── okm-protocol/          # 长度前缀帧协议、JSON-RPC 2.0 消息、能力位与 DTO
│   ├── okm-hook-runtime/      # 原生 Hook 通信库（OVERLAPPED Named Pipe + WS 桥接，导出 C ABI）
│   ├── okm-core/              # 引擎探测、游戏库、SessionManager、提取器、AI 客户端、词表、智能解压与日志
│   ├── okm-injector/          # 四模式注入器（x86 / x64）
│   ├── okm-proxy-dll/         # version.dll 被动代理（完整转发 17 个系统导出函数）
│   └── okm-hook-rgss/         # RPG Maker XP / VX / VX Ace 无依赖 Rust Hook（兼容 x86/x64）
├── native/
│   ├── CMakeLists.txt         # C++20 原生构建（支持 -DOKM_ARCH=x86/x64 自动匹配运行时库）
│   ├── third_party/minhook/   # 内嵌 MinHook（BSD-2-Clause）
│   ├── hook-mvmz/             # RPG Maker MV/MZ 与 TyranoScript/Electron 引导 Hook
│   ├── hook-wolf/             # WOLF RPG Editor AOB 特征码 Hook 与存档隔离
│   ├── hook-renpy/            # Ren'Py Python C API 引导 Hook
│   ├── hook-krkr/             # KiriKiri 2/Z TVPGetFunctionExporter Hook
│   └── hook-srpg/             # SRPG Studio IActiveScript/JScript Hook
├── agents/                    # mvmz-agent.js、tyrano-agent.js、renpy_agent.py、krkr-agent.tjs、srpg-agent.js
├── src-tauri/                 # Tauri v2 桌面壳，管理进程生命周期、实时 AI 翻译队列与解压任务（unpacker_runtime）
├── frontend/                  # Vue 3 + Vite + Pinia + Tailwind CSS v4 前端
├── signatures/wolf/           # WOLF RPG 外部 JSON AOB 特征码库
└── scripts/                   # build-phase1.ps1 等构建与打包脚本
```

---

## 3. 宿主核心模块（`okm-core`）

### 3.1 游戏库与原子持久化
- 数据存放于可执行文件同级 `data/`（便携模式），使用 JSON + 临时文件原子替换写入。
- 保存游戏 ID、路径、PE 位数、自动/手动引擎类型、启动模式、附加参数、外部词表路径与显示模式（原文 / 译文 / 双语）。

### 3.2 多引擎静态探测（Engine Detector）
1. **PE 头分析**：解析目标 `x86` / `x64` 架构及常见加壳/打包特征（如 Enigma Virtual Box 等）。
2. **目录与文件特征匹配**：识别 7 个已支持运行时修改的引擎，以及 Unity、Unreal、Godot、RM2000/2003 等静态探测条目。
3. **环境与冲突检查**：扫描 MV/MZ `js/plugins.js` 中可能冲突的旧版翻译插件并给出提示。

### 3.3 多会话隔离与数值锁（SessionManager）
- 每个挂载进程拥有独立的 `sessionId`、Named Pipe 以及绑定到具体会话的 `SessionMeta`（`gameId` / `translationMode` / `glossaryPath`），禁止跨会话串线。
- `SessionManager::call` 对出站队列发送与响应等待共享同一超时截止时间，避免管道阻塞导致调用无限挂起。
- 数值锁优先下发 `lock.set` 在引擎帧末钳制；其余引擎由宿主轮询补写。

### 3.4 外部词表与 AI 翻译管线
- 支持扁平键值对 JSON（兼容 `ManualTransFile.json`）与结构化词表 JSON，纯宿主/UI 侧查表渲染，不污染存档。
- AI 翻译支持 OpenAI 兼容接口、Gemini Native、Anthropic Native，API Key 通过 Windows DPAPI 加密存储。
- 内置递归拆批、截断检测、部分 JSON 抢救、退避重试、控制符/Ren'Py 标记校验、人名保留、人工锁定保护及目标语言感知的质量纠错提示。

---

## 4. 四模式统一原生注入架构

提供独立编译的 `x86` 与 `x64` 注入器（`okm-injector`）与代理库（`okm-proxy-dll`）：

| 模式 | 枚举值 | 核心机制 | 适用场景 |
| :--- | :--- | :--- | :--- |
| **1. 挂起注入** | `oep` | `CreateProcessW(..., CREATE_SUSPENDED)` 创建挂起进程 → 写入共享内存配置并通过 `CreateRemoteThread(LoadLibraryW)` 加载 Hook DLL → `ResumeThread` | 大多数未加壳本地单机游戏，确保引擎初始化前完成注入 |
| **2. 被动代理 DLL** | `proxy` | 启动前检测并临时部署 `version.dll`（转发全部 17 个系统导出函数）→ 以挂起方式启动游戏并提前写入 `BootConfig` 后恢复主线程 → 进程退出后由清理监视器自动卸载 | 加壳 exe（如 Enigma Virtual Box）或主动注入受阻场景；若目录已存在非本项目 `version.dll` 则拒绝覆盖 |
| **3. 运行时 PID 附着** | `pid` | 对运行中进程执行 `OpenProcess` + `VirtualAllocEx` + `WriteProcessMemory` + `CreateRemoteThread(LoadLibraryW)` | 游戏已手动启动、或需跳过启动器直接附着主进程 |
| **4. 等待外部进程** | `wait_external` | 宿主正常拉起启动器，轮询进程树匹配目标 exe 后执行附着注入 | Steam 二次拉起或多段启动器游戏 |

> **无文件配置传递**：注入前宿主创建命名共享内存 `Local\OKM_Boot_<pid>`（包含 `pipeName`、`engineId`、`authNonce`、`agentPath` 等），Hook DLL 在工作线程中通过 `read_boot_config_retry` 读取，避免在游戏目录残留配置文件。

---

## 5. 通信安全与依赖合规

- **Named Pipe DACL**：创建管道时显式设置安全描述符，仅允许当前登录用户访问。
- **WebSocket 鉴权**：本地 WS 桥接仅监听 `127.0.0.1`，使用每次会话随机生成的 `authNonce` 校验连接。
- **LAN WebUI 模块状态**：`okm-core` 中的 `lan_webui` 模块已收敛为仅监听 `127.0.0.1`、带 5 次失败锁定与 Token 过期及白名单 RPC 校验，当前版本界面与默认配置中已关闭该入口。
- **开源依赖**：Tauri v2（MIT / Apache-2.0）、Vue 3 / Pinia / Vite（MIT）、Tokio / Serde（MIT / Apache-2.0）、`windows-rs`（MIT / Apache-2.0）、MinHook（BSD-2-Clause），全部兼容 GPL-3.0 净室开源分发。
