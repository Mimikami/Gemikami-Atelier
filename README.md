<div align="center">
  <img src="src-tauri/icons/icon.png" width="128" alt="Gemikami Atelier" />
  <h1>Gemikami Atelier（基米神工坊）</h1>
  <p>面向多引擎同人游戏的<strong>净室开源修改与实时 AI 翻译工具</strong>（支持 Windows x86 / x64）</p>
  <p>
    <strong>中文</strong> | <a href="README_EN.md">English</a> · <a href="https://gemikami.mimikami.top">项目主页</a>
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

## 支持引擎一览

| 引擎 | 运行期修改 | 提取与实时 AI 翻译 |
| :--- | :--- | :--- |
| **RPG Maker MV / MZ** (`rm-mvmz`) | ✅ 完整支持 | ✅ 完整支持 |
| **RPG Maker XP / VX / VX Ace** (`rm-rgss`) | ✅ 完整支持 | ✅ 完整支持 |
| **TyranoScript / Electron** (`tyrano-webshell`) | ✅ 完整支持 | ✅ 完整支持 |
| **Ren'Py** (`renpy` 7.x / 8.x) | ✅ 完整支持 | ✅ 完整支持 |
| **SRPG Studio** (`srpg-studio`) | ✅ 完整支持 | ✅（加密包需启动后提取） |
| **WOLF RPG Editor** (`wolf-rpg` 2.x / 3.x) | ✅ 完整支持 | 暂不支持 |
| **KiriKiri 2 / KiriKiri Z** (`krkr`) | ✅ 完整支持 | 暂不支持 |

---

## 核心功能

- **游戏修改**：货币、无敌（HP/MP/TP）、不遇敌、穿墙、移速/倍速、道具与装备编辑、开关/变量、角色属性、地图事件/瞬移、JSON 数据浏览与多模式数值锁定（精确 / 下限 / 上限），支持游戏库自动封面与毛玻璃多列卡片、文件缺失警示与重新定位、单游戏专注模式、重命名、损坏配置恢复与便携存档备份。
- **AI 翻译工作台与实时 AI 翻译**：支持 OpenAI 兼容、Google Gemini、Anthropic Claude 及自定义接口（本地 DPAPI 加密保存 Key）；提供离线提取、术语表、人名保留开关、批量预翻与多种格式导入导出，游戏内支持**本地词表 / 本地 + 实时 AI 补翻**无缝切换，并支持滚动对话前瞻预翻（关闭 / 5 / 12 / 25 句四档预设，邻近小批优先、静默更新不打断阅读）、可选当前地图/场景预载与轻量前文参考。
- **智能解压**：支持多层嵌套自动穿透（图种、视频隐写、伪装/混淆、加密 `.enc` 与分卷合并）、本地密码字典与内层加密就地续解，解压后可一键扫描并加入游戏库。
- **内置日区兼容**：自动识别纯日区游戏并解决乱码与闪退，无需额外系统转区。
- **外观主题、多语言与自动更新**：提供图标配色的深色模式、浅色模式与跟随系统一键切换，内置简体中文、English、日本語界面，并支持启动静默检查更新、可选 HTTP 代理与加速镜像预设、强制 SHA-256 校验及失败自动回滚的便携版升级。

---

## 快速上手

1. 前往 [Releases](https://github.com/Mimikami/Gemikami-Atelier/releases) 下载最新 `Gemikami-Atelier-v0.3.4-windows-x64.zip`。
2. 解压至任意可写目录（请勿放在需要管理员权限的系统受保护目录）。
3. 运行 `gemikami-atelier.exe`，选择或拖入游戏主程序 `.exe`，点击 **启动并注入** 即可。

> **使用提示**
> - 加密封包（如 SRPG Studio 加密 `data.dts`）需先「启动并注入」后再执行「提取游戏文本」。
> - 「本地 + 实时 AI 补翻」受网络与 API 限流影响，长篇剧情建议先在工作台批量预翻，再用实时模式查漏补缺。
> - 直接绘制在 PNG/CG 图片中的美术字无法通过文本 Hook 翻译。

---

## 从源码构建（Windows x64 + x86）

<details>
<summary>展开查看完整构建与测试命令</summary>

前置环境：**Rust** `1.92+`（含 `x86_64-pc-windows-msvc` 与 `i686-pc-windows-msvc`）、**Node.js** `20+` + **pnpm**、**Visual Studio 2022 Build Tools**（C++ 桌面开发 + CMake）。

在 **x64 Native Tools Command Prompt for VS 2022** 中执行：

```powershell
pnpm --dir frontend install
pnpm --dir frontend run build

cargo build -p okm-hook-runtime --release
cmake -S native -B native/build-x64 -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release
cmake --build native/build-x64

cargo test --workspace
node agents/mvmz/mvmz-agent.test.mjs
node agents/tyrano/tyrano-agent.test.mjs
node agents/srpg/srpg-agent.test.mjs
python agents/renpy/renpy_agent.test.py

cargo build -p gemikami-atelier -p okm-injector -p okm-hook-rgss --release
```

如需构建 **x86（32 位游戏支持）**，请另开 **x86 Native Tools Command Prompt**（`vcvarsamd64_x86.bat`）：

```powershell
cargo build -p okm-hook-runtime --release --target i686-pc-windows-msvc
cmake -S native -B native/build-x86 -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release -DOKM_ARCH=x86
cmake --build native/build-x86
cargo build -p okm-injector -p okm-proxy-dll -p okm-hook-rgss --release --target i686-pc-windows-msvc
```

</details>

---

## 开发文档

- [01-architecture.md](docs/01-architecture.md) — 系统架构与注入流水线
- [02-protocol-spec.md](docs/02-protocol-spec.md) — 通信帧格式与 JSON-RPC 2.0 协议
- [03-engine-adapters.md](docs/03-engine-adapters.md) — 引擎适配矩阵与实现规范
- [04-ui-and-roadmap.md](docs/04-ui-and-roadmap.md) — 前端架构、多语言与开发路线图

---

## 图标署名与开源协议

- **应用图标声明（非 GPL 视觉资产）**：应用图标形象改编自 **ZipZipPipe** 创作的动态 Gemini 形象（原出处：[bilibili.com/opus/1233069202138464289](https://www.bilibili.com/opus/1233069202138464289)），仅用于本开源项目的非商业软件标识，原形象版权归原作者所有，**不包含在 GPL-3.0 授权范围内**。若您基于本项目代码进行商业分发或以纯 GPL-3.0 协议重新分发，请自行替换应用图标及相关角色视觉素材。
- **开源依赖**：[MinHook](https://github.com/TsudaKageyu/minhook)（BSD-2-Clause）、[Tauri v2](https://tauri.app/)（MIT / Apache-2.0）、[Vue 3](https://vuejs.org/)（MIT）、[Lucide Icons](https://lucide.dev/)（ISC）。
- **开源协议**：本项目源代码以 **[GNU General Public License v3.0 (GPL-3.0)](LICENSE)** 净室开源；任何基于本项目的修改或衍生分发均须遵循 GPL-3.0 协议并开放对应源代码。欢迎阅读 [CONTRIBUTING.md](CONTRIBUTING.md) 参与贡献！
