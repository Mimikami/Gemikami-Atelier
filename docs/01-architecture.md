# 01 - 系统架构设计（Architecture）

## 1. 设计目标与约束

- **多引擎统一抽象**：上层 UI 与宿主不直接耦合任何具体引擎的内存布局或脚本 API，统一通过能力协商（Capability Negotiation）与 JSON-RPC 2.0 协议驱动底层适配器。
- **双架构（x86 / x64）无缝调度**：同人游戏既有 32 位（RGSS1/2/3、WOLF 2.x/3.x、老版 NW.js），也有 64 位（新版 NW.js/MZ、Unity/Unreal x64）。宿主进程（x64）通过 PE 头探测自动匹配注入器与 Hook DLL 位数。
- **无网络劫持的本地 IPC**：避免依赖容易被系统代理、AdGuard、杀软流量过滤拦截的明文本地 HTTP/WS 端口，原生链路默认走 **Windows Named Pipe**，纯前端/沙箱环境走带 Token 的 localhost WebSocket。
- **跨平台演进**：先集中精力把 Windows 做到极致兼容，但所有宿主核心逻辑（`okm-core`）通过 `Transport` 与 `ProcessLauncher` trait 隔离 OS 细节，便于后期扩展 Linux（Wine/Proton）与 Android（Winlator）。

---

## 2. 系统总体架构与进程拓扑

```mermaid
flowchart TD
    subgraph Host["Gemikami Atelier Host Process (Tauri v2 / Rust x64)"]
        UI["Vue 3 + TS + Tailwind UI"]
        Core["okm-core: Library / Detector / Session / Locks / Glossary"]
        WebUI["Optional LAN WebUI (Axum + WS + PIN)"]
        PipeSrv["Named Pipe Server (Primary IPC)"]
        WSSrv["Local WebSocket Server (Fallback IPC)"]
        Core --> PipeSrv
        Core --> WSSrv
        UI <--> Core
        WebUI <--> Core
    end

    subgraph Injector["Native Injection Layer (x86 & x64)"]
        Inj["okm-injector (OEP / PID / Watcher)"]
        Proxy["okm-proxy-dll (version.dll / winmm.dll)"]
    end

    subgraph Game["Target Game Process (x86 or x64)"]
        Hook["Engine Hook DLL (Rust or C++20)"]
        Runtime["okm-hook-runtime (C ABI Named Pipe Client)"]
        VM["Engine VM / Memory (V8 / Ruby / Wolf / ...)"]
        Hook --> Runtime
        Hook <--> VM
    end

    Core -->|"Spawn or Attach"| Inj
    Core -.->|"Deploy on demand"| Proxy
    Inj -->|"LoadLibrary"| Hook
    Proxy -->|"Load Hook DLL"| Hook
    Runtime <-->|"Length-Prefixed JSON-RPC 2.0"| PipeSrv
    VM -.->|"WebView2 / Browser WS + Token"| WSSrv
```

### 2.1 典型启动与附着时序

```mermaid
sequenceDiagram
    participant U as User / UI
    participant H as okm-core (Host)
    participant I as okm-injector
    participant G as Game Process
    participant R as okm-hook-runtime

    U->>H: 点击启动游戏 (附带引擎与注入配置)
    H->>H: 探测 PE 位数 (x86/x64) 与加壳特征
    H->>H: 创建 Named Pipe 服务端 (生成随机 nonce)
    H->>I: 调用对应位数注入器 (传入 PID/Exe、Hook DLL 路径、Pipe 名)
    I->>G: 以挂起状态启动或附加目标进程，注入 Hook DLL
    G->>R: DllMain 启动工作线程，调用 okm_rt_init(pipe_name)
    R->>H: 连接 Named Pipe，发送 session.ready (含 engineId 与 capabilities)
    H->>U: 推送引擎就绪事件，解锁对应修改面板
    U->>H: 修改变量/开启数值锁
    H->>R: JSON-RPC state.set / lock.set
    R->>G: Hook DLL 在游戏主线程安全点写入并回执结果
```

---

## 3. Monorepo 目录结构规划（待初始化）

> 注：当前阶段仅输出设计文档，以下目录结构将在确认后于 Milestone 0 初始化。

```text
Gemikami Atelier/
├── Cargo.toml                  # Rust Workspace 根配置
├── package.json                # 前端包管理 (pnpm)
├── LICENSE                     # GPL-3.0 开源协议
├── README.md
├── docs/                       # 架构、协议、引擎适配与路线图文档
├── signatures/                 # 社区可维护的外部特征码与偏移规则库
│   └── wolf/                   # WOLF RPG 各版本 AOB 签名 JSON
├── crates/
│   ├── okm-protocol/           # 共享协议模型、JSON-RPC 类型、能力 ID、错误码
│   ├── okm-core/               # 宿主核心：游戏库、引擎探测、会话、数值锁、词表、LAN WebUI
│   ├── okm-injector/           # 独立/库形态注入器 (同时编译 x86 与 x64 目标)
│   ├── okm-proxy-dll/          # 被动代理 DLL (version.dll / winmm.dll，x86/x64)
│   ├── okm-hook-runtime/       # 原生 Hook 公共运行时：Named Pipe 客户端 + C ABI 导出
│   └── okm-hook-rgss/          # RGSS (XP/VX/VXAce) Rust Hook DLL 示例
├── native/                     # C++20 原生 Hook 模块 (CMake + MinHook/SafetyHook)
│   ├── cmake/
│   ├── common/                 # 引入 okm_runtime.h 与公共 AOB 扫描工具
│   ├── hook-mvmz/              # MV/MZ V8 / WebView2 原生引导 Hook
│   └── hook-wolf/              # WOLF RPG AOB 特征码 Hook DLL (x86)
├── src-tauri/                  # Tauri v2 桌面壳入口，桥接 okm-core 与前端 IPC
├── frontend/                   # Vue 3 + TypeScript + Vite + Tailwind CSS
│   └── src/
│       ├── i18n/               # zh-CN / en / ja 三语语言包
│       ├── stores/             # Pinia 状态管理 (library, session, glossary, locks)
│       └── views/              # 游戏库、修改工作台、WOLF 运行时导入向导、WebUI 设置
└── scripts/                    # x86/x64 联合构建、打包与签名校验脚本
```

---

## 4. 宿主核心模块设计（`okm-core`）

### 4.1 游戏库管理（Game Library）
- **持久化存储**：本地数据存放于 `%APPDATA%/Gemikami Atelier/`（便携模式支持同目录 `data/`），使用 `SQLite`（或轻量 JSON + 原子写）保存：
  - 游戏元数据：唯一 ID（基于规范化路径哈希）、标题、Exe 路径、工作目录、PE 位数、自动/手动指定引擎 ID、自定义图标。
  - 注入配置：`launchMode`（`oep` / `proxy` / `pid` / `wait_external`）、附加命令行参数、冲突插件忽略开关。
  - 词表配置：绑定的外部翻译词表路径（如 `ManualTransFile.json`）及显示模式（原文 / 译文 / 双语）。

### 4.2 多引擎探测器（Engine Detector）
按“零误判优先”原则，分三步完成静态指纹识别：
1. **PE 头文件分析**：解析 DOS/NT Header 获取目标架构（`x86` / `x64` / `.NET CLR`），并检测常见加壳/打包特征（如 Enigma Virtual Box、UPX、ASPack 等），用于自动建议注入策略（例如检测到 Enigma Virtual Box 时提示或优先建议被动代理模式，规避 OEP 崩溃）。
2. **目录与特征文件扫描**：按引擎特征文件、DLL 依赖及特定目录结构匹配（详见 [03-engine-adapters.md](03-engine-adapters.md) 第 1 节全量矩阵）。
3. **冲突插件与环境预检**：
   - 检查 MV/MZ `js/plugins.js` 是否启用了第三方旧版翻译插件（如 `mtool_translator.js`、`JtJsonTranslationManager.js`）并给出温和提示。
   - 检查路径是否包含非 ASCII 字符或只读权限异常。

### 4.3 会话与数值锁管理器（Session & Lock Manager）
- **多会话隔离**：支持同时挂载多个游戏进程，每个进程分配独立 `sessionId` 与专属 Named Pipe。
- **统一锁引擎**：支持两种锁执行路径：
  - **引擎内高频锁（优先）**：将锁规则通过 `lock.set` 下发至 Hook 端，在游戏主循环帧末（如 `Graphics.update` / `SceneManager.update`）直接钳制数值，零 IPC 抖动、防掉血瞬间穿帮。
  - **宿主定时补写锁（兜底）**：对于暂不支持帧内 Hook 的引擎，由宿主以可配置间隔（默认 100ms）下发写入命令。

### 4.4 外部翻译词表解析器（Glossary Resolver）
- **兼容格式**：
  - 标准扁平键值对 JSON（兼容 `ManualTransFile.json`：`{"原文": "译文"}`），自动忽略 `MTool_Meta_DO_NOT_REMOVE*` 等元信息键。
  - 扩展结构化词表 JSON（可按分类区分 `items` / `weapons` / `armors` / `skills` / `actors` / `switches` / `variables`）。
- **纯 UI 映射**：词表仅在宿主与前端内存索引中完成查表渲染，支持前端实时切换 **原文 / 译文 / 原文+译文双语**，绝不写回游戏进程。

### 4.5 可选局域网 WebUI（LAN WebUI Server）
- 默认关闭，用户在设置或会话顶部一键开启。
- 内嵌 `Axum` HTTP + WebSocket 服务，直接托管编译后的前端静态资源（或开发期代理）。
- **安全机制**：绑定局域网端口（如 `:17890`），首次开启生成 6 位随机 **PIN 码**（或展示带一次性 Token 的二维码），鉴权通过后下发短期 Session Cookie/Token，防止同网段未授权访问。

---

## 5. 四模式统一原生注入架构

为兼顾标准游戏、Steam 二次拉起游戏、加壳/打包游戏与运行中游戏，实现与 MTool 对齐的四模式注入器（`okm-injector` + `okm-proxy-dll`），均提供独立编译的 `x86` 与 `x64` 产物：

| 模式 | 枚举值 | 核心机制 | 适用场景 | 杀软/系统权限注意事项 |
| :--- | :--- | :--- | :--- | :--- |
| **1. 主动 OEP 注入** | `oep` | `CreateProcessW(..., CREATE_SUSPENDED)` 创建挂起进程 → 写入远程线程载荷或修改入口上下文加载 `okm-hook-*.dll` → `ResumeThread` | 大多数未加壳本地单机游戏，确保引擎初始化前即完成 Hook | 若游戏要求管理员权限（Win32 Error 740），需提示以管理员重启宿主 |
| **2. 被动代理 DLL** | `proxy` | 向游戏目录临时部署 `version.dll` 或 `winmm.dll`（`okm-proxy-dll`），转发全部原始系统导出函数并异步加载指定 Hook DLL | 加壳 exe（如 Enigma Virtual Box）、OEP 注入闪退、绕过主动注入拦截 | **原生防误覆写保护**：部署前检查目录是否已存在非 Gemikami Atelier 的同名 DLL（如游戏自带插件或 DXVK/SpecialK），存在则拒绝覆盖并提示改用其他模式；游戏退出或用户点击卸载时自动清理 |
| **3. 运行时 PID 附着** | `pid` | 枚举运行中进程或由用户拾取窗口 → `OpenProcess` + `VirtualAllocEx` + `WriteProcessMemory` + `CreateRemoteThread(LoadLibraryW)` | 游戏已手动启动、或需跳过前端启动器直接附着主进程 | 需向 Hook DLL 传递环境配置（可通过共享内存块 `Local\OKM_CFG_<pid>` 写入 JSON 配置，避免写游戏目录临时文件） |
| **4. 等待外部进程** | `wait_external` | 宿主先正常拉起启动器/Steam URL，随后轮询进程树创建（WMI / `CreateToolhelp32Snapshot` 匹配目标 exe 路径或子进程），捕获新 PID 后立即执行附着或 OEP 挂起注入 | Steam DRM 重启链、RPG Maker/Unity 多段启动器 | 设定可配置超时（默认 60s），支持手动取消与命中日志回显 |

> **配置传递无文件化**：注入前宿主创建命名共享内存 `Local\OKM_Boot_<pid>`（包含 `pipeName`、`engineId`、`authNonce`、`runtimePath` 等），Hook DLL 在 `DllMain` 工作线程中直接读取，彻底避免在游戏根目录残留大量配置文件。

---

## 6. 跨平台抽象设计（面向 Linux / Android 演进）

虽然 v1 仅交付 Windows，但在 `okm-core` 中强制使用以下抽象边界：

1. **传输抽象 `TransportServer` / `TransportClient`**：
   - Windows：Named Pipe（`\\.\pipe\Gemikami Atelier.<pid>.<nonce>`）。
   - 未来 Linux / Android：Unix Domain Socket（`/tmp/okm-<pid>.sock` 或抽象命名空间 Socket）。
   - Web / 沙箱兜底：WebSocket（`ws://127.0.0.1:<port>?token=<nonce>`）。
2. **进程与注入抽象 `PlatformLauncher`**：
   - Windows：`Win32Launcher`（实现上述四模式注入）。
   - 未来 Linux：`WineProtonLauncher`（通过 `WINEDLLOVERRIDES="version=n,b"` 零侵入加载代理 DLL，或 `LD_PRELOAD` / Proton 环境变量启动）。
   - 未来 Android：`WinlatorLauncher` / `NativeAndroidAdapter`（由 Tauri Android 壳提供统一前端，通过本地 Socket 连接 Winlator 容器内代理或原生调试桥）。

---

## 7. 安全与开源合规性

### 7.1 本地通信安全
- **Named Pipe DACL**：创建管道时显式设置安全描述符（Security Descriptor），仅允许当前登录用户（Current User SID）读写，拒绝其他本地用户或匿名访问。
- **WebSocket Token 校验**：本地 WS 服务仅监听 `127.0.0.1`，每次启动随机生成 256-bit `authNonce`，未携带有效 Token 的连接立即断开并记录告警。

### 7.2 GPL-3.0 第三方依赖合规检查
| 组件类别 | 拟用库示例 | 许可证 | 与 GPL-3.0 兼容性 |
| :--- | :--- | :--- | :--- |
| 桌面框架 | Tauri v2 | MIT / Apache-2.0 | 兼容（可并入 GPL-3.0 作品） |
| 前端框架 | Vue 3 / Vite / Tailwind CSS / Pinia | MIT | 兼容 |
| Rust 异步与序列化 | `tokio` / `serde` / `serde_json` / `axum` | MIT / Apache-2.0 | 兼容 |
| Windows API 绑定 | `windows-rs` | MIT / Apache-2.0 | 兼容 |
| C++ Inline Hook | MinHook（BSD-2-Clause）/ SafetyHook（BSL-1.0） | BSD-2 / Boost | 兼容 |
| WOLF 官方运行时 | 官方闭源 `Game.exe` 等 | 专有软件 | **不纳入仓库**，仅由用户按引导自行本地导入，程序作为外部执行器调用 |
