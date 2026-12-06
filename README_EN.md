<div align="center">
  <img src="src-tauri/icons/icon.png" width="128" alt="Gemikami Atelier" />
  <h1>Gemikami Atelier（基米神工坊）</h1>
  <p>A <strong>clean-room, open-source</strong> multi-engine runtime game modification framework for RPG Maker, WOLF RPG, and beyond.</p>
  <p>
    <a href="README.md">中文</a> | <strong>English</strong>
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

## Overview

**Gemikami Atelier** is a clean-room, open-source multi-engine game modification framework built on **Tauri v2 (Rust + Vue 3)** and a **pluggable Engine Adapter architecture**. It supports native Windows x86 / x64 injection and communicates over Windows Named Pipes (`JSON-RPC 2.0`), bypassing system proxies and local port firewalls.

---

## v0.1.0 Key Features

### 1. Supported Engines
- **RPG Maker MV / MZ (`rm-mvmz`)**: Dual-channel injection via OEP-suspended `main.js` redirection and CDP attach.
- **RPG Maker XP / VX / VX Ace (`rm-rgss`)**: Dependency-free Rust hook (`okm_hook_rgss`) + Ruby 1.8/1.9/3.x bridge, compatible with packed official `RGSS301.dll` (`.vxdata`).
- **WOLF RPG Editor (`wolf-rpg` 2.x / 3.x)**: External JSON AOB pattern matching to attach directly to original executables (`SysDB`, `UserDB`, `CDataBase`, `CommonVars`), plus optional official runtime auto-download and save isolation (`Save_Gemikami/`).

### 2. Built-in Japanese Locale Layer
- Automatically detects Shift-JIS / CP932 Japanese games (including `Game.ini` inspection) and hooks CP932 / `ja-JP (0x0411)` / font / window title APIs early at startup to prevent mojibake and crashes without external locale tools, with optional `LEProc.exe` fallback.

### 3. Capability-Gated Workbench
- **Overview & Battle**: Currency editing, God Mode (HP/MP/TP max or custom lock), No Encounter, Noclip (`through`), move/game speed multiplier, quick scene jump, recovery actions, and one-click battle win/escape/lose.
- **Inventory**: Search and edit items, weapons, and armors, plus unlock-all.
- **Switches & Variables**: Filter and modify global Switches, Variables, and map Self-Switches.
- **Actors & Party**: Edit HP/MP/TP, level, EXP, base stats & `paramPlus`, party membership, class, states, skills, and equipment slots.
- **Map, Events & Common Events**: Inspect map events & command lists, teleport by coordinates, toggle all Self-Switches, and trigger Common Events.
- **Data Inspector & Multi-Mode Freeze**: JSON tree browser, `exact` / `min` / `max` value locks with persistent local presets, portable save backups, external `ManualTransFile.json` bilingual UI glossary mapping (display-only in the tool UI), auto-disconnect on game exit, and optional LAN WebUI remote control.

---

## Quick Start

### Option 1: Portable Release (Recommended)
1. Download `Gemikami-Atelier-v0.1.0-windows-x64.zip` from [Releases](https://github.com/Mimikami/Gemikami-Atelier/releases).
2. Extract to a writable folder.
3. Launch `gemikami-atelier.exe`, click **Select Game (.exe)** or drag & drop `Game.exe` / `GamePro.exe`, then click **Launch & Inject**.

### Option 2: Build from Source (Windows x64 + x86)

Prerequisites:
- **Rust** `1.80+` (`x86_64-pc-windows-msvc` and `i686-pc-windows-msvc`)
- **Node.js** `20+` and **pnpm**
- **Visual Studio 2022 Build Tools** (Desktop development with C++ and CMake)

From **x64 Native Tools Command Prompt for VS 2022**:

```powershell
# 1. Install and build frontend
pnpm --dir frontend install
pnpm --dir frontend run build

# 2. Build unified IPC runtime & x64 native hooks (including MinHook)
cargo build -p okm-hook-runtime --release
cmake -S native -B native/build-x64 -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release
cmake --build native/build-x64

# 3. Run workspace & MV/MZ Agent tests
cargo test --workspace
node agents/mvmz/mvmz-agent.test.mjs

# 4. Build desktop host & RGSS hook
cargo build -p gemikami-atelier -p okm-injector -p okm-hook-rgss --release
```

To build **x86 (32-bit game support)** hooks and injector, run in **x86 Native Tools Command Prompt** (`vcvarsamd64_x86.bat`):

```powershell
cargo build -p okm-hook-runtime --release --target i686-pc-windows-msvc
cmake -S native -B native/build-x86 -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release -DOKM_ARCH=x86
cmake --build native/build-x86
cargo build -p okm-injector -p okm-proxy-dll -p okm-hook-rgss --release --target i686-pc-windows-msvc
```

---

## Documentation

- [docs/01-architecture.md](docs/01-architecture.md) — System architecture, IPC topology, injection pipeline, and GPL-3.0 compliance
- [docs/02-protocol-spec.md](docs/02-protocol-spec.md) — Named Pipe / WebSocket framing, C ABI runtime, JSON-RPC 2.0 spec
- [docs/03-engine-adapters.md](docs/03-engine-adapters.md) — Engine compatibility matrix and adapter implementation specs
- [docs/04-ui-and-roadmap.md](docs/04-ui-and-roadmap.md) — Frontend architecture, i18n, and development roadmap

---

## Icon & Third-Party Credits

- **App Icon Attribution**: The application icon character is adapted from the dynamic Gemini character created by **ZipZipPipe**: [https://www.bilibili.com/opus/1233069202138464289](https://www.bilibili.com/opus/1233069202138464289). It is used solely as the non-commercial open-source identifier of this project, and all rights to the original character artwork belong to **ZipZipPipe**. If the original creator has any concerns, please open an Issue and we will address it promptly.
- **Open-Source Dependencies**:
  - [MinHook](https://github.com/TsudaKageyu/minhook) (BSD-2-Clause)
  - [Tauri v2](https://tauri.app/) (MIT / Apache-2.0)
  - [Vue 3](https://vuejs.org/) (MIT) & [Lucide Icons](https://lucide.dev/) (ISC)

---

## License & Compliance

- Licensed under **[GNU General Public License v3.0 (GPL-3.0)](LICENSE)**.
- Strictly **clean-room**: this repository contains zero decompiled proprietary code, game executables, or closed-source engine runtime binaries.

See [CONTRIBUTING.md](CONTRIBUTING.md) to get involved!
