<div align="center">
  <img src="src-tauri/icons/icon.png" width="128" alt="Gemikami Atelier" />
  <h1>Gemikami Atelier（基米神工坊）</h1>
  <p>面向 RPG Maker / WOLF RPG 及多引擎同人游戏的<strong>净室开源修改器框架</strong></p>
  <p>
    <strong>中文</strong> | <a href="README_EN.md">English</a>
  </p>
  <p>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-blue.svg" alt="License: GPL-3.0" /></a>
    <a href="https://github.com/Mimikami/Gemikami-Atelier/actions/workflows/ci.yml"><img src="https://github.com/Mimikami/Gemikami-Atelier/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
    <img src="https://img.shields.io/badge/Tauri-v2-24C8DB.svg" alt="Tauri v2" />
    <img src="https://img.shields.io/badge/Rust-2021-orange.svg" alt="Rust" />
    <img src="https://img.shields.io/badge/Vue-3-42b883.svg" alt="Vue 3" />
  </p>
</div>

---

## 项目简介

**Gemikami Atelier（基米神工坊）** 是一个完全开源、净室（Clean-Room）实现的多引擎游戏运行期修改框架，基于 **Tauri v2（Rust + Vue 3）** 与 **可插拔引擎适配器（Engine Adapter）** 架构构建，原生支持 Windows x86 / x64 双架构注入，并通过 Named Pipe JSON-RPC 2.0 通信绕过系统代理与本地端口拦截。

---

## v0.2.6 核心特性

### 0. v0.2.6 重点更新（实时 AI 翻译稳定性与多引擎加固）
- **Ren'Py 实时 AI 全面加固**：修复 `SetWindowTitle` 与 GIL 死锁、实现主线程周期刷新与控件树即时重绘、守卫 `display_say` 的 `what` 不变量防止异常崩溃、多语言游戏先解析当前语言再去重、自动跳过 `{#file_time}` 与纯 `strftime` 存档时间、新增 `[var]`/`{tag}` 三层防崩溃保护与自愈、拦截译文插值/去标签回流。
- **RGSS / MVMZ / Tyrano 稳定性提升**：修复 RGSS 实时重绘 `Fiber.yield` 截断与标题闪烁；限制 `data.snapshot` 载荷上限并增加 IPC 帧大小保护，防止大工程打开数据修改页断开连接。
- **AI 质量与人名保护**：新增「保留角色人名（暂不翻译）」开关、智能源语言识别与日文假名/原文照抄自动纠错重试。

### 1. 已支持引擎（7 大引擎全量适配修改）
- **RPG Maker MV / MZ（`rm-mvmz`）**：支持 OEP 挂起文件重定向拦截 `main.js` 与 CDP 注入双通道，即开即用。
- **RPG Maker XP / VX / VX Ace（`rm-rgss`）**：自研无依赖 Rust Hook（`okm_hook_rgss`）+ Ruby 1.8/1.9/3.x 桥接，兼容 `.vxdata` 加壳官方 `RGSS301.dll`。
- **WOLF RPG Editor（`wolf-rpg` 2.x / 3.x）**：基于外部 JSON AOB 特征码直连原版进程识别静态数据库（SysDB / UserDB / CDataBase / CommonVars），并支持首次启动自动下载官方纯净运行时与可选存档隔离（`Save_Gemikami/`）。
- **TyranoScript / Electron（`tyrano-webshell`）**：支持自动拉起 CDP 调试端口（Keep-Alive HTTP + WebSocket）并注入 Tyrano 控制台，读取/修改 `f` / `sf` / `tf` 变量、跳转剧本标签、全屏/跳过控制与动态对象下钻修改。
- **Ren'Py（`renpy` 7.x / 8.x）**：原生 Python C API Hook（`okm_renpy_hook`），自动兼容 Python 2.7（UCS2/UCS4）与 Python 3.x，支持 `renpy.store` 深度嵌套对象下钻浏览、数值修改、数值锁定、快捷回滚/快进与 Python 求值台。
- **KiriKiri 2 / KiriKiri Z（`krkr`）**：原生 TJS2 `iTVPFunctionExporter` 桥接（`okm_krkr_hook`），支持 `f` / `sf` / `tf` / `global`（含 `kag.flags` / `sflags` / `tflags`）变量读写、锁定、`adv.control`（快进/自动/快速存档读档/剧本标签跳转）与 TJS2 求值台。
- **SRPG Studio（`srpg-studio`）**：原生 `IActiveScript` JScript/COM 桥接（`okm_srpg_hook`），支持全局开关/变量、金钱与奖励点数、当前队伍/角色全属性与成长率编辑、安全处理标题画面空列表以及 JScript 求值台。

### 2. AI 翻译工作台与实时 AI 翻译（v0.2.5 重点新增）
- **支持翻译与实时 AI 的 5 大引擎**：
  - **RPG Maker MV / MZ（`rm-mvmz`）**：离线提取对话、选项、数据库与 `Note` 文本（跳过 `GraphicalDesignMode.js` 等开发插件与技术参数键），支持游戏内实时词库替换与 AI 补翻。
  - **RPG Maker XP / VX / VX Ace（`rm-rgss`）**：类/属性感知 Ruby Marshal 解析（跳过动画/图块等非文本数据与 Ruby 脚本注释/正则），Hook `Window_Base` / `Game_Message` / `Bitmap` 实现实时翻译与窗口标题动态翻译。
  - **TyranoScript / Electron（`tyrano-webshell`）**：引号感知 `.ks` 剧本与 `glink` / `ptext` / `chara` / `speaker` 提取（支持 `app.asar` 解包），结合运行期字体与对话重绘实现实时翻译。
  - **Ren'Py（`renpy` 7.x / 8.x）**：支持 `.rpy` 与 `.rpyc`（含 `PyExpr` 界面按钮、`Menu`、`Character` 与 `renpy.notify`）提取，运行期自动同步窗口标题与台词翻译。
  - **SRPG Studio（`srpg-studio`）**：针对未加密资源与脚本提供离线扫描；若 `data.dts` 已加密，启动游戏后点击「提取游戏文本」可通过引擎运行时自动提取全库与台词，并支持游戏内实时翻译。
- **AI 翻译工作台能力**：
  - 支持 OpenAI 兼容、Google Gemini 原生、Anthropic Claude 原生及自定义端点（API Key 经 Windows DPAPI 本地加密存储），支持在线拉取模型列表、提示词风格预设与专有术语表。
  - 支持批量 AI 翻译、单条重翻、锁定保护（防覆盖）、提取时自动清理历史无效条目、「清空项目文本（保留已锁定与术语表）」以及 `ManualTransFile.json` / 完整工程 JSON / CSV / TXT 多格式导入导出（默认以项目名命名）。
- **游戏内实时 AI 翻译栏**：支持 **关闭 / 本地译文表（自动采集）/ 本地 + 实时 AI 补翻** 三种模式，游玩过程中未命中的新台词可自动送入 AI 补翻并回写词库。

### 3. 外观主题与关于
- **图标风格双主题**：参照应用图标的星夜紫蓝与暖金星光配色，提供**深色模式（星夜工坊）**、**浅色模式（星光晨雾）**与**跟随系统**切换（侧边栏左下角支持一键直达）。
- **设置页「关于」卡片**：展示版本、GPL-3.0 协议与 GitHub 仓库地址，支持一键打开或复制。

### 4. 当前不足与已知限制
- **WOLF RPG 与 KiriKiri 2/Z 翻译功能暂已屏蔽**：因自绘/引擎内排版机制导致混杂日文、选项空白或显示异常，v0.2.5 已暂时屏蔽这两款引擎的文本提取与实时翻译入口（**内存修改器功能仍正常可用**）。
- **加密封包需运行时提取**：例如 SRPG Studio 的加密 `data.dts` 或部分自定义封包，离线静态扫描无法直接读取，需要先点击「启动并注入」再执行「提取游戏文本」。
- **实时 AI 翻译延迟与 API 限流**：开启「本地 + 实时 AI 补翻」时，响应速度受网络与模型提供商并发/限流影响，长篇剧情仍建议先在工作台完成批量预翻。
- **图片文字与固定 UI 框限制**：直接绘制在 PNG/CG 图片中的美术字无法通过文本 Hook 翻译；部分游戏对文本框做了固定像素裁切，较长的中文译文可能出现换行或边缘裁切。
- **高度魔改插件与动态拼接文本**：依赖复杂脚本动态拼接的文本可能无法被离线扫描覆盖或无法精确匹配运行时原文，需结合实时采集与工作台手动微调锁定。

### 5. 内置纯日区兼容层（Built-in JP Locale，28 项核心 Hook）
- 自动识别纯日区 Shift-JIS / CP932 游戏（支持 `Game.ini` 日文字符检测与模式覆盖），在 `DllMain` 同步打入主程序早期 IAT 补丁并挂载 28 项 MinHook 钩子（涵盖 `GetACP`/`LCID`/`MultiByteToWideChar`/`WideCharToMultiByte`、`ntdll!Rtl*`/`NtQueryDefaultLocale`/`NtQueryDefaultUILanguage`、`GetCommandLineA`/`GetModuleFileNameA`/`CreateFileA`/`FindFirstFileA` 及 `DefWindowProcA`/`SetWindowTextA`/`MessageBoxA`），采用动态 Win32 `TlsAlloc` 避免多线程空指针闪退，无需额外系统转区即可解决乱码与闪退；同时保留可选外部 `LEProc.exe` 回退。

### 6. 修改工作台功能（按引擎能力动态显示）
- **主页控制**：货币（所持金）修改、无敌模式（HP/MP/TP 锁上限或自定义值）、不遇敌、穿墙、移速/游戏倍速、自动保存/手动备份存档、快速跳转场景（菜单/状态/读档/标题等）、清图/清事件/恢复卡死。
- **背包与装备**：道具 / 武器 / 防具检索、数量增减与全图鉴解锁。
- **开关与变量**：全局开关（Switches）、全局变量（Variables）、事件独立开关（Self-Switches）批量检索与修改。
- **角色与队伍**：HP / MP / TP、等级、经验、8 维基础属性与加值（`paramPlus`）、入队/离队、职业、状态异常、技能学习、装备槽位编辑。
- **地图与事件 / 公共事件**：查看当前地图事件列表与指令流、点击坐标瞬移、批量切换独立开关、触发公共事件。
- **数据浏览器与多模式锁定**：JSON 树状数据浏览、支持精确值（`exact`）/ 下限（`min`）/ 上限（`max`）数值锁定与本地锁定预设保存。
- **辅助生态**：外部 `ManualTransFile.json` 词表双语显示（仅在修改器 UI 显示，不篡改游戏剧情）、游戏退出自动断开会话、便携目录存档备份与诊断包导出、可选局域网 WebUI 遥控。

---

## 快速上手

### 方式一：直接下载便携版（推荐）
1. 前往 [Releases](https://github.com/Mimikami/Gemikami-Atelier/releases) 下载最新 `Gemikami-Atelier-v0.2.6-windows-x64.zip`。
2. 解压至任意目录（**请勿放在需要管理员权限的受保护系统目录**）。
3. 运行 `gemikami-atelier.exe`，点击 **选择游戏 (.exe)** 或直接将游戏的 `Game.exe` / `GamePro.exe` 拖入窗口，点击 **启动并注入** 即可。

### 方式二：从源码构建（Windows x64 + x86）

前置环境：
- **Rust** `1.80+`（需安装 `x86_64-pc-windows-msvc` 与 `i686-pc-windows-msvc` 目标）
- **Node.js** `20+` 与 **pnpm**
- **Visual Studio 2022 Build Tools**（桌面开发 C++ 工作负载 + CMake）

在 **x64 Native Tools Command Prompt for VS 2022**（或先加载 `vcvars64.bat`）中执行：

```powershell
# 1. 安装并构建前端
pnpm --dir frontend install
pnpm --dir frontend run build

# 2. 构建统一通信运行时与 x64 原生 Hook（含 MinHook）
cargo build -p okm-hook-runtime --release
cmake -S native -B native/build-x64 -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release
cmake --build native/build-x64

# 3. 运行工作区测试与各引擎 Agent 端到端测试
cargo test --workspace
node agents/mvmz/mvmz-agent.test.mjs
node agents/tyrano/tyrano-agent.test.mjs
node agents/srpg/srpg-agent.test.mjs
python agents/renpy/renpy_agent.test.py

# 4. 构建桌面端主程序与 RGSS Hook
cargo build -p gemikami-atelier -p okm-injector -p okm-hook-rgss --release
```

如需构建 **x86（32 位游戏支持）** Hook 与注入器，请另开 **x86 Native Tools Command Prompt**（`vcvarsamd64_x86.bat`）：

```powershell
cargo build -p okm-hook-runtime --release --target i686-pc-windows-msvc
cmake -S native -B native/build-x86 -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release -DOKM_ARCH=x86
cmake --build native/build-x86
cargo build -p okm-injector -p okm-proxy-dll -p okm-hook-rgss --release --target i686-pc-windows-msvc
```

---

## 文档与路线图

| 文档 | 内容摘要 |
| :--- | :--- |
| [01-architecture.md](docs/01-architecture.md) | 系统总体架构、进程与 IPC 拓扑、四模式注入流水线与 GPL-3.0 合规性 |
| [02-protocol-spec.md](docs/02-protocol-spec.md) | Named Pipe / WebSocket 帧格式、C ABI 运行时头文件、JSON-RPC 2.0 协议全集 |
| [03-engine-adapters.md](docs/03-engine-adapters.md) | 多引擎兼容矩阵、Phase 1 三大引擎深度适配方案与后续引擎规划 |
| [04-ui-and-roadmap.md](docs/04-ui-and-roadmap.md) | Vue 3 前端架构、三语 i18n 与 Milestone 开发路线图 |

---

## 图标与第三方致谢

- **应用图标形象声明**：本项目的应用图标形象改编自 **ZipZipPipe** 创作的动态 Gemini 形象，原出处链接：[https://www.bilibili.com/opus/1233069202138464289](https://www.bilibili.com/opus/1233069202138464289)。该形象仅用于本开源项目的非商业软件标识，原形象版权归原作者 **ZipZipPipe** 所有；如原作者对使用方式有任何意见，请随时通过 GitHub Issue 联系，我们将第一时间配合处理。
- **开源依赖**：
  - [MinHook](https://github.com/TsudaKageyu/minhook)（BSD-2-Clause）：Windows API Hooking
  - [Tauri v2](https://tauri.app/)（MIT / Apache-2.0）：跨平台桌面宿主框架
  - [Vue 3](https://vuejs.org/)（MIT）与 [Lucide Icons](https://lucide.dev/)（ISC）

---

## 开源协议与合规声明

- 本项目采用 **[GNU General Public License v3.0 (GPL-3.0)](LICENSE)** 协议开源，严禁闭源二次分发或商业倒卖。
- 本项目坚持 **净室（Clean-Room）** 实现原则，仓库内**不包含**任何第三方闭源工具代码、游戏可执行文件或专有引擎运行时二进制文件。

欢迎阅读 [CONTRIBUTING.md](CONTRIBUTING.md) 参与贡献！
