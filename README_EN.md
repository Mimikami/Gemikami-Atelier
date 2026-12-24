<div align="center">
  <img src="src-tauri/icons/icon.png" width="128" alt="Gemikami Atelier" />
  <h1>Gemikami Atelier（基米神工坊）</h1>
  <p>A <strong>clean-room, open-source</strong> multi-engine game modification & live AI translation tool for Windows (x86 / x64).</p>
  <p>
    <a href="README.md">中文</a> | <strong>English</strong> · <a href="https://gemikami.mimikami.top">Homepage</a>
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

## Supported Engines

| Engine | Runtime Modification | Extraction & Live AI Translation |
| :--- | :--- | :--- |
| **RPG Maker MV / MZ** (`rm-mvmz`) | ✅ Full Support | ✅ Full Support |
| **RPG Maker XP / VX / VX Ace** (`rm-rgss`) | ✅ Full Support | ✅ Full Support |
| **TyranoScript / Electron** (`tyrano-webshell`) | ✅ Full Support | ✅ Full Support |
| **Ren'Py** (`renpy` 7.x / 8.x) | ✅ Full Support | ✅ Full Support |
| **SRPG Studio** (`srpg-studio`) | ✅ Full Support | ✅ (Launch first for encrypted archives) |
| **WOLF RPG Editor** (`wolf-rpg` 2.x / 3.x) | ✅ Full Support | Not Yet Supported |
| **KiriKiri 2 / KiriKiri Z** (`krkr`) | ✅ Full Support | Not Yet Supported |

---

## Core Features

- **Game Modification**: Currency, God Mode (HP/MP/TP), No Encounter, Noclip, move/game speed multiplier, inventory/equipment editing, switches & variables, party/actor stats, map events & teleport, JSON data inspector with multi-mode value freeze (`exact` / `min` / `max`), automatic game covers with frosted-glass responsive cards, missing-exe relocation, single-game focus mode, library renaming, corrupted-config recovery, and portable save backups.
- **AI Translation Workbench & Live AI**: Supports OpenAI-compatible, Google Gemini, Anthropic Claude, and custom endpoints (API keys encrypted locally via Windows DPAPI); includes offline extraction, glossary, character-name preservation toggle, batch pre-translation, multi-format import/export, and in-game **Local Dict / Local + Live AI** switching with rolling dialogue lookahead pre-translation (Off / 5 / 12 / 25 presets, near-first silent updates), optional current-map/scene preload, and lightweight previous-line context.
- **Smart Archive Unpacker**: Automatically drills through nested archives (image/video steganography, disguised/XOR payloads, encrypted `.enc`, and split volumes), supports a local password dictionary and in-place resume for encrypted inner layers, and scans extracted folders straight into your game library.
- **Built-in Japanese Locale**: Automatically detects Japanese Shift-JIS games to prevent mojibake and crashes without external locale emulators.
- **Themes, Localization & Self-Updater**: Icon-inspired Dark, Light, and System themes with a trilingual UI (简体中文 / English / 日本語), plus silent startup update checks, optional HTTP proxy & verified mirror presets, mandatory SHA-256 verification, and rollback-safe portable upgrades.

---

## Quick Start

1. Download `Gemikami-Atelier-v0.3.4-windows-x64.zip` from [Releases](https://github.com/Mimikami/Gemikami-Atelier/releases).
2. Extract to any writable folder (avoid administrator-protected system directories).
3. Launch `gemikami-atelier.exe`, select or drag & drop the game's `.exe`, and click **Launch & Inject**.

> **Tips**
> - Encrypted archives (such as encrypted SRPG Studio `data.dts`) require launching and injecting the game before clicking **Extract Game Text**.
> - **Local + Live AI** depends on network latency and API rate limits; batch pre-translating long scripts in the workbench is recommended.
> - Text baked directly into PNG/CG artwork cannot be translated via text hooks.

---

## Build from Source (Windows x64 + x86)

<details>
<summary>Expand full build and test commands</summary>

Prerequisites: **Rust** `1.92+` (`x86_64-pc-windows-msvc` and `i686-pc-windows-msvc`), **Node.js** `20+` + **pnpm**, and **Visual Studio 2022 Build Tools** (Desktop C++ + CMake).

From **x64 Native Tools Command Prompt for VS 2022**:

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

For **x86 (32-bit game support)**, open **x86 Native Tools Command Prompt** (`vcvarsamd64_x86.bat`):

```powershell
cargo build -p okm-hook-runtime --release --target i686-pc-windows-msvc
cmake -S native -B native/build-x86 -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release -DOKM_ARCH=x86
cmake --build native/build-x86
cargo build -p okm-injector -p okm-proxy-dll -p okm-hook-rgss --release --target i686-pc-windows-msvc
```

</details>

---

## Documentation

- [docs/01-architecture.md](docs/01-architecture.md) — System architecture and injection pipeline
- [docs/02-protocol-spec.md](docs/02-protocol-spec.md) — Framing and JSON-RPC 2.0 protocol spec
- [docs/03-engine-adapters.md](docs/03-engine-adapters.md) — Engine compatibility matrix and adapter specs
- [docs/04-ui-and-roadmap.md](docs/04-ui-and-roadmap.md) — Frontend architecture, i18n, and roadmap

---

## Icon Attribution & License

- **App Icon Attribution (Non-GPL Visual Asset)**: Adapted from the dynamic Gemini character created by **ZipZipPipe** ([bilibili.com/opus/1233069202138464289](https://www.bilibili.com/opus/1233069202138464289)), used solely as the non-commercial open-source identifier of this project. All rights to the original artwork belong to **ZipZipPipe**, and the icon asset is **excluded from the GPL-3.0 license grant**—please replace the application icon and character artwork if redistributing commercially or under GPL-only terms.
- **Open-Source Dependencies**: [MinHook](https://github.com/TsudaKageyu/minhook) (BSD-2-Clause), [Tauri v2](https://tauri.app/) (MIT / Apache-2.0), [Vue 3](https://vuejs.org/) (MIT), [Lucide Icons](https://lucide.dev/) (ISC).
- **License**: Source code is released under **[GNU General Public License v3.0 (GPL-3.0)](LICENSE)** as a clean-room implementation; any modified or derivative distributions must remain open-source under GPL-3.0. See [CONTRIBUTING.md](CONTRIBUTING.md) to contribute!
