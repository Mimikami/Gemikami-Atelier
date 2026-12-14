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

## v0.2.6 Key Features

### 0. What's New in v0.2.6 (Live AI Stability & Multi-Engine Hardening)
- **Ren'Py Live AI Hardening**: Fixed GIL/SDL2 `SetWindowTitle` deadlock with a main-thread periodic refresh pump & live displayable tree redraw, enforced `display_say` `what` invariant, resolved active game language before capture to prevent multilingual duplicates, skipped `{#file_time}` and pure `strftime` save timestamps, added 3-layer `[var]`/`{tag}` crash protection & auto-heal, and prevented interpolated/tag-stripped Chinese backflow.
- **RGSS / MVMZ / Tyrano Stability**: Fixed RGSS `Fiber.yield` truncation & window title flickering during live translation; bounded `data.snapshot` payloads with an IPC frame-size guard to prevent disconnects on large projects.
- **AI Quality & Name Preservation**: Added a "Preserve Character Names" toggle, smart source-language resolution, and automatic retry guards against kana leaks and untranslated echoes.

### 1. Supported Engines (7 Engines for Modification)
- **RPG Maker MV / MZ (`rm-mvmz`)**: Dual-channel injection via OEP-suspended `main.js` redirection and CDP attach.
- **RPG Maker XP / VX / VX Ace (`rm-rgss`)**: Dependency-free Rust hook (`okm_hook_rgss`) + Ruby 1.8/1.9/3.x bridge, compatible with packed official `RGSS301.dll` (`.vxdata`).
- **WOLF RPG Editor (`wolf-rpg` 2.x / 3.x)**: External JSON AOB pattern matching to attach directly to original executables (`SysDB`, `UserDB`, `CDataBase`, `CommonVars`), plus optional official runtime auto-download and save isolation (`Save_Gemikami/`).
- **TyranoScript / Electron (`tyrano-webshell`)**: Automatic CDP debug attach (Keep-Alive HTTP + WebSocket) with `f` / `sf` / `tf` variable editing, scenario label jumping, skip/auto controls, and nested object drill-down.
- **Ren'Py (`renpy` 7.x / 8.x)**: Native Python C API hook (`okm_renpy_hook`) supporting both Python 2.7 (UCS2/UCS4) and Python 3.x, nested `renpy.store` inspection, value editing/locking, rollback/skip controls, and Python eval console.
- **KiriKiri 2 / KiriKiri Z (`krkr`)**: Native TJS2 `iTVPFunctionExporter` bridge (`okm_krkr_hook`) with runtime ABI calibration, `f` / `sf` / `tf` / `global` (`kag.flags`/`sflags`/`tflags`) editing & locking, `adv.control`, and TJS2 eval console.
- **SRPG Studio (`srpg-studio`)**: Native `IActiveScript` JScript/COM bridge (`okm_srpg_hook`) for global switches/variables, currency/bonus points, unit stats & growth rates, safe title-screen handling, and JScript eval console.

### 2. AI Translation Workbench & Live AI Translation (New in v0.2.5)
- **5 Engines Supported for Extraction & Live Translation**:
  - **RPG Maker MV / MZ (`rm-mvmz`)**: Offline extraction of dialogue, choices, database, and `Note` entries (filtering dev-only plugins and technical parameter keys), plus live dictionary replacement & AI fallback.
  - **RPG Maker XP / VX / VX Ace (`rm-rgss`)**: Class/ivar-aware Ruby Marshal parsing (skipping animations/tilesets and Ruby comments/regexes), hooking `Window_Base` / `Game_Message` / `Bitmap` for live translation & title updates.
  - **TyranoScript / Electron (`tyrano-webshell`)**: Quote-aware `.ks` scenario, `glink`, `ptext`, `chara`, and `speaker` extraction (including `app.asar`), paired with live text & UI redraw.
  - **Ren'Py (`renpy` 7.x / 8.x)**: Extracts `.rpy` and `.rpyc` (`PyExpr` UI buttons, `Menu`, `Character`, `renpy.notify`) with live dialogue & window title translation.
  - **SRPG Studio (`srpg-studio`)**: Static script scanning plus runtime extraction after launching the game when `data.dts` is encrypted, with live in-game translation.
- **Workbench Capabilities**:
  - Multi-provider AI configuration (OpenAI-compatible, Google Gemini native, Anthropic Claude native, custom endpoints; API keys encrypted locally via Windows DPAPI), model list fetching, prompt presets, and custom term glossary.
  - Batch AI translation, single-entry re-translation, lock protection, auto-pruning of invalid entries on extraction, "Clear Unlocked Entries", and multi-format import/export (`ManualTransFile.json`, Project JSON, CSV, TXT using project titles as default filenames).
- **In-Game Realtime AI Bar**: Switch between **Off**, **Local Dict (Auto-Capture)**, and **Local + Live AI Fallback** to translate newly encountered lines on the fly.

### 3. Themes & About
- **Icon-Inspired Light / Dark / System Themes**: Modeled after the app icon's cosmic indigo, violet, and warm gold palette, with a 3-way quick switcher in the bottom-left sidebar and Appearance + About cards (with GitHub repository link) in Settings.

### 4. Known Limitations
- **WOLF RPG & KiriKiri 2/Z translation is currently disabled/masked**: Memory modification remains fully available, while text extraction and live translation are masked due to unresolved mixed-language/blank-choice/rendering issues in custom text pipelines.
- **Encrypted archives require runtime extraction**: Encrypted `data.dts` (SRPG Studio) or custom-packed scripts cannot be read offline; launch the game first, then click "Extract Game Text".
- **Realtime AI latency & rate limits**: Live AI fallback depends on network latency and provider rate limits; batch pre-translation in the workbench is recommended for long scripts.
- **Image-baked text & fixed-size UI boxes**: Text rendered inside PNG/CG assets cannot be translated via text hooks, and longer translations may wrap or clip in tight fixed-width UI containers.
- **Heavily customized plugins / dynamic string concatenation**: Dynamic runtime formatting may require manual review and locking in the workbench.

### 5. Built-in Japanese Locale Layer (28 Hooks)
- Automatically detects Shift-JIS / CP932 Japanese games (including `Game.ini` inspection), applies synchronous early EXE IAT patches in `DllMain` plus 28 MinHook detours (`GetACP`/`LCID`/`MultiByteToWideChar`/`WideCharToMultiByte`, `ntdll!Rtl*`/`NtQueryDefaultLocale`/`NtQueryDefaultUILanguage`, `GetCommandLineA`/`GetModuleFileNameA`/`CreateFileA`/`FindFirstFileA`, and `DefWindowProcA`/`SetWindowTextA`/`MessageBoxA`) backed by dynamic Win32 `TlsAlloc` to prevent mojibake and crashes without external locale tools, with optional `LEProc.exe` fallback.

### 6. Capability-Gated Workbench
- **Overview & Battle**: Currency editing, God Mode (HP/MP/TP max or custom lock), No Encounter, Noclip (`through`), move/game speed multiplier, quick scene jump, recovery actions, and one-click battle win/escape/lose.
- **Inventory**: Search and edit items, weapons, and armors, plus unlock-all.
- **Switches & Variables**: Filter and modify global Switches, Variables, and map Self-Switches.
- **Actors & Party**: Edit HP/MP/TP, level, EXP, base stats & `paramPlus`, party membership, class, states, skills, and equipment slots.
- **Map, Events & Common Events**: Inspect map events & command lists, teleport by coordinates, toggle all Self-Switches, and trigger Common Events.
- **Data Inspector & Multi-Mode Freeze**: JSON tree browser, `exact` / `min` / `max` value locks with persistent local presets, portable save backups, external `ManualTransFile.json` bilingual UI glossary mapping (display-only in the tool UI), auto-disconnect on game exit, and optional LAN WebUI remote control.

---

## Quick Start

### Option 1: Portable Release (Recommended)
1. Download `Gemikami-Atelier-v0.2.6-windows-x64.zip` from [Releases](https://github.com/Mimikami/Gemikami-Atelier/releases).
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

# 3. Run workspace & engine agent tests
cargo test --workspace
node agents/mvmz/mvmz-agent.test.mjs
node agents/tyrano/tyrano-agent.test.mjs
node agents/srpg/srpg-agent.test.mjs
python agents/renpy/renpy_agent.test.py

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
