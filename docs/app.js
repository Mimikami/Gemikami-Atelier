(() => {
  "use strict";

  const THEME_KEY = "gemikami.docs.theme";
  const LANG_KEY = "gemikami.docs.lang";
  const REPO_API_LATEST = "https://api.github.com/repos/Mimikami/Gemikami-Atelier/releases/latest";
  const FALLBACK_VERSION = "v0.2.5";
  const FALLBACK_ZIP_URL =
    "https://github.com/Mimikami/Gemikami-Atelier/releases/download/v0.2.5/Gemikami-Atelier-v0.2.5-windows-x64.zip";
  const FALLBACK_ASSET_NAME = "Gemikami-Atelier-v0.2.5-windows-x64.zip";
  const FALLBACK_DATE = "2026-12-07";

  const I18N = {
    "zh-CN": {
      "meta.title": "Gemikami Atelier（基米神工坊）— 多引擎游戏修改与实时 AI 翻译框架",
      "meta.description":
        "开源净室多引擎同人游戏运行期修改器与实时 AI 翻译工作台，支持 RPG Maker、WOLF RPG、TyranoScript、Ren'Py、KiriKiri、SRPG Studio，Windows x86/x64 原生免装便携版。",

      "skip.content": "跳到正文内容",
      "brand.name": "Gemikami Atelier",
      "brand.sub": "基米神工坊 · GPL-3.0",
      "nav.overview": "概览",
      "nav.modding": "运行期修改",
      "nav.translation": "实时 AI 翻译",
      "nav.engines": "支持引擎",
      "nav.download": "下载",
      "nav.menuAria": "切换导航菜单",
      "theme.aria": "切换外观主题",
      "theme.system": "跟随系统",
      "theme.light": "星光晨雾（浅色）",
      "theme.dark": "星夜工坊（深色）",
      "lang.aria": "切换界面语言",

      "hero.badgeVersion": "最新版本 v0.2.5",
      "hero.badgeClean": "净室开源 GPL-3.0",
      "hero.titleLine1": "多引擎游戏",
      "hero.titleAccent": "运行期修改与实时 AI 翻译",
      "hero.subtitle":
        "基于 Tauri v2（Rust + Vue 3）构建的净室开源桌面工坊。无需解包源码即可注入 Windows x86 / x64 同人游戏，一站完成数值修改、内置日区转区兼容与游戏内实时 AI 翻译。",
      "hero.ctaDownload": "下载 Windows 便携版",
      "hero.ctaGithub": "查看 GitHub 仓库",
      "hero.metaOs": "Windows 10 / 11 (x64 & x86)",
      "hero.metaIpc": "Named Pipe JSON-RPC 2.0",
      "hero.metaPortable": "解压即用 · 免安装",

      "showcase.pill1": "7 大引擎修改支持",
      "showcase.pill2": "5 大引擎实时 AI 翻译",
      "showcase.pill3": "28 项内置日区兼容 Hook",
      "showcase.pill4": "x86 / x64 双架构注入",

      "mod.eyebrow": "Runtime Modification",
      "mod.title": "按引擎能力自适应的运行期修改工作台",
      "mod.desc":
        "通过外部特征码、原生 C API / Ruby / TJS2 / JScript 桥接与 CDP 调试通道直接读写游戏运行态内存，并借助 Named Pipe 绕过本地代理与端口拦截。",
      "mod.card1Title": "主页与战斗控制",
      "mod.card1Text":
        "所持金编辑、无敌模式（HP/MP/TP 锁上限或自定义）、不遇敌、穿墙、移速与游戏倍速调节、快速跳转场景及一键战斗胜负控制。",
      "mod.card2Title": "角色、队伍与背包",
      "mod.card2Text":
        "实时修改角色 HP/MP/TP、等级、经验、8 维基础属性与成长加值（paramPlus）、技能、装备槽，以及道具/武器/防具检索与全图鉴解锁。",
      "mod.card3Title": "开关、变量与地图事件",
      "mod.card3Text":
        "批量检索并修改全局开关（Switches）、全局变量（Variables）、事件独立开关（Self-Switches），支持坐标瞬移、事件流查看与触发公共事件。",
      "mod.card4Title": "数据浏览器与多模式锁定",
      "mod.card4Text":
        "树状 JSON 数据下钻浏览与脚本求值台（Python / TJS2 / JScript），支持精确值（exact）、下限（min）、上限（max）锁定与本地预设保存。",
      "mod.card5Title": "内置纯日区兼容层（28 项 Hook）",
      "mod.card5Text":
        "自动识别 Shift-JIS / CP932 游戏并在 DllMain 同步挂载 28 项 MinHook 钩子（动态 Win32 TlsAlloc 防多线程闪退），无需系统转区即可解决乱码。",
      "mod.card6Title": "安全隔离与便携辅助生态",
      "mod.card6Text":
        "支持 OEP 挂起 / Proxy DLL / PID 附加 / 等待外部启动四模式注入；提供 WOLF 存档隔离、自动备份、退出自动断连与可选局域网 WebUI 遥控。",

      "ai.eyebrow": "Realtime AI Translation",
      "ai.title": "从离线预翻到游戏内实时 AI 补翻的完整闭环",
      "ai.desc":
        "专为同人游戏打造的双轨翻译流水线：先在工作台批量提取净化并预翻，游玩时遇到未命中新台词再由游戏内悬浮控制栏即时调用 AI 补翻并回写词库。",
      "ai.step1Badge": "STEP 01 · 提取与净化",
      "ai.step1Title": "多引擎精准提取与自动去噪",
      "ai.step1Text":
        "支持离线扫描（含 .rpyc PyExpr、引号感知 Tyrano .ks、Ruby Marshal）及 SRPG Studio 加密 data.dts 运行期提取；自动过滤技术参数键与乱码，支持保留已锁定条目的「清空项目文本」。",
      "ai.step2Badge": "STEP 02 · 工作台预翻",
      "ai.step2Title": "多模型批量翻译与术语护航",
      "ai.step2Text":
        "支持 OpenAI 兼容、Google Gemini 原生、Anthropic Claude 原生与自定义端点，API Key 经 Windows DPAPI 本地加密存储。内置提示词预设、专有术语表、单条重翻与锁定防覆盖。",
      "ai.step3Badge": "STEP 03 · 实时补翻",
      "ai.step3Title": "游戏内三态实时 AI 翻译栏",
      "ai.step3Text":
        "Hook 对话框、选项、Bitmap 与窗口标题实现无感替换；游玩过程中未命中本地词库的新文本可自动送入 AI 补翻并写回本地，越玩越完整。",
      "ai.modeOff": "关闭翻译",
      "ai.modeLocal": "本地译文表（自动采集）",
      "ai.modeHybrid": "本地 + 实时 AI 补翻",
      "ai.feat1Title": "多格式导入与导出",
      "ai.feat1Text":
        "原生支持 ManualTransFile.json、完整工程 JSON、CSV 与 TXT 导入导出，默认自动以当前项目名称命名导出文件。",
      "ai.feat2Title": "双语词表 UI 辅助",
      "ai.feat2Text":
        "修改器工作台支持挂载外部 ManualTransFile.json 词表，在道具、技能与变量界面同步显示双语对照，不篡改游戏本体。",

      "engines.eyebrow": "Engine Compatibility Matrix",
      "engines.title": "7 大主流同人引擎支持矩阵",
      "engines.desc":
        "v0.2.5 已实现 7 大引擎全量修改支持，并为其中 5 大引擎开放了文本提取与游戏内实时 AI 翻译。",
      "engines.thEngine": "引擎名称",
      "engines.thMod": "运行期修改",
      "engines.thTrans": "提取与实时 AI 翻译",
      "engines.thNote": "适配机制与说明",
      "engines.statusModOk": "完整支持",
      "engines.statusTransOk": "已开放（实时 AI）",
      "engines.statusTransRuntime": "已开放（加密包需运行期提取）",
      "engines.statusTransMasked": "暂已屏蔽（仅修改可用）",

      "engines.mvmzName": "RPG Maker MV / MZ",
      "engines.mvmzNote": "OEP 挂起拦截 main.js + CDP 双通道；跳过开发插件与技术键",
      "engines.rgssName": "RPG Maker XP / VX / VX Ace",
      "engines.rgssNote": "自研无依赖 Rust Hook + Ruby 桥接；兼容 .vxdata 加壳与 Window_Base/Bitmap 重绘",
      "engines.tyranoName": "TyranoScript / Electron",
      "engines.tyranoNote": "自动拉起 CDP 调试端口；引号感知 .ks 提取（含 app.asar 解包）与脚本跳转",
      "engines.renpyName": "Ren'Py (7.x / 8.x)",
      "engines.renpyNote": "原生 Python 2.7/3.x C API Hook；支持 .rpy/.rpyc (PyExpr) 提取与标题同步翻译",
      "engines.srpgName": "SRPG Studio",
      "engines.srpgNote": "原生 IActiveScript JScript/COM 桥接；未加密离线扫描，加密 data.dts 启动后实时提取",
      "engines.wolfName": "WOLF RPG Editor (2.x / 3.x)",
      "engines.wolfNote": "外部 JSON AOB 特征码直连 + 官方运行时下载/存档隔离；翻译因自绘混杂问题暂屏蔽",
      "engines.krkrName": "KiriKiri 2 / KiriKiri Z",
      "engines.krkrNote": "原生 TJS2 iTVPFunctionExporter 桥接与求值台；翻译因排版渲染问题暂屏蔽",

      "limits.title": "已知限制与使用建议",
      "limits.item1":
        "WOLF RPG 与 KiriKiri 2/Z 的文本提取与实时翻译入口在 v0.2.5 暂已屏蔽（内存修改器仍完整可用）。",
      "limits.item2":
        "SRPG Studio 加密 data.dts 等封包无法离线读取，请先点击「启动并注入」，再执行「提取游戏文本」。",
      "limits.item3":
        "开启「本地 + 实时 AI 补翻」受网络与 API 并发限流影响，长篇剧情建议先在工作台批量预翻，再用实时模式查漏补缺。",
      "limits.item4":
        "直接绘制在 PNG/CG 图片中的美术字无法通过文本 Hook 翻译；固定像素裁切文本框在译文过长时可能出现换行或边缘裁切。",

      "dl.eyebrow": "Download & Quick Start",
      "dl.title": "立即下载便携版，三步开启星夜工坊",
      "dl.desc":
        "自动同步 GitHub Releases 最新稳定构建，内置 x64 与 x86 双架构注入器及全部引擎适配模块。",
      "dl.btnPrimary": "下载 Windows 便携压缩包",
      "dl.btnRelease": "查看 Release 更新日志",
      "dl.pillVersionPrefix": "版本：",
      "dl.pillSizePrefix": "大小：",
      "dl.pillSizeFallback": "约 35–45 MB (x64+x86)",
      "dl.pillDatePrefix": "发布：",
      "dl.req": "运行环境：Windows 10 / 11（支持 64 位与 32 位游戏）· 请解压至非系统受保护的可写目录",
      "dl.step1Title": "下载并解压",
      "dl.step1Text": "下载便携版 ZIP 并解压至任意可写目录（勿放在 Program Files 等受限路径），运行 gemikami-atelier.exe。",
      "dl.step2Title": "添加游戏并启动注入",
      "dl.step2Text": "点击「选择游戏 (.exe)」或直接将 Game.exe / GamePro.exe 拖入窗口，按需勾选日区兼容后点击「启动并注入」。",
      "dl.step3Title": "开始修改或 AI 翻译",
      "dl.step3Text": "连接成功后即可在修改工作台编辑数值，或在 AI 翻译工作台批量预翻并开启游戏内实时 AI 补翻。",

      "footer.docsTitle": "技术文档与源码",
      "footer.docArch": "系统架构 (01)",
      "footer.docProto": "IPC 协议 (02)",
      "footer.docAdapters": "引擎矩阵 (03)",
      "footer.docUi": "路线图 (04)",
      "footer.license":
        "本项目采用 GNU General Public License v3.0 (GPL-3.0) 开源协议，严格遵循净室（Clean-Room）实现原则，仓库内不包含任何第三方闭源工具或游戏专有运行时。",
      "footer.iconCreditPrefix": "应用图标形象声明：改编自 ",
      "footer.iconCreditAuthor": "ZipZipPipe",
      "footer.iconCreditSuffix":
        " 创作的动态 Gemini 形象，仅用于本开源项目非商业软件标识，原形象版权归原作者所有。"
    },

    en: {
      "meta.title": "Gemikami Atelier — Multi-Engine Game Modifier & Realtime AI Translation",
      "meta.description":
        "Clean-room, open-source GPL-3.0 runtime game modifier and AI translation workbench for RPG Maker, WOLF RPG, TyranoScript, Ren'Py, KiriKiri, and SRPG Studio on Windows x86/x64.",

      "skip.content": "Skip to main content",
      "brand.name": "Gemikami Atelier",
      "brand.sub": "Clean-Room · GPL-3.0",
      "nav.overview": "Overview",
      "nav.modding": "Modification",
      "nav.translation": "AI Translation",
      "nav.engines": "Engines",
      "nav.download": "Download",
      "nav.menuAria": "Toggle navigation menu",
      "theme.aria": "Switch color theme",
      "theme.system": "System",
      "theme.light": "Starlight Mist (Light)",
      "theme.dark": "Midnight Atelier (Dark)",
      "lang.aria": "Switch language",

      "hero.badgeVersion": "Latest Release v0.2.5",
      "hero.badgeClean": "Clean-Room GPL-3.0",
      "hero.titleLine1": "Multi-Engine",
      "hero.titleAccent": "Runtime Modding & Live AI Translation",
      "hero.subtitle":
        "A clean-room, open-source desktop studio built with Tauri v2 (Rust + Vue 3). Inject directly into Windows x86 / x64 indie games for live memory editing, built-in Japanese locale support, and in-game realtime AI translation.",
      "hero.ctaDownload": "Download Windows Portable",
      "hero.ctaGithub": "View on GitHub",
      "hero.metaOs": "Windows 10 / 11 (x64 & x86)",
      "hero.metaIpc": "Named Pipe JSON-RPC 2.0",
      "hero.metaPortable": "Portable ZIP · Ready to Run",

      "showcase.pill1": "7 Engines for Modding",
      "showcase.pill2": "5 Engines for Live AI Translation",
      "showcase.pill3": "28 Built-in JP Locale Hooks",
      "showcase.pill4": "Native x86 & x64 Injection",

      "mod.eyebrow": "Runtime Modification",
      "mod.title": "Capability-Gated Runtime Modification Workbench",
      "mod.desc":
        "Read and mutate live game state via external AOB signatures, native C API / Ruby / TJS2 / JScript bridges, and CDP attach — communicating over Named Pipes to bypass proxies and port firewalls.",
      "mod.card1Title": "Overview & Battle Controls",
      "mod.card1Text":
        "Edit currency, enable God Mode (HP/MP/TP max or custom lock), No Encounter, Noclip, move/game speed multipliers, quick scene jumps, and instant battle win/escape/lose.",
      "mod.card2Title": "Actors, Party & Inventory",
      "mod.card2Text":
        "Edit HP/MP/TP, level, EXP, 8 base stats and paramPlus, party members, classes, skills, and equipment slots, plus full item/weapon/armor search and unlock-all.",
      "mod.card3Title": "Switches, Variables & Events",
      "mod.card3Text":
        "Filter and modify global Switches, Variables, and map Self-Switches in bulk, inspect map event command lists, teleport by coordinates, and trigger Common Events.",
      "mod.card4Title": "Data Inspector & Multi-Mode Freeze",
      "mod.card4Text":
        "Browse nested JSON trees and evaluate scripts (Python / TJS2 / JScript) with exact, min, and max value locks plus persistent local presets.",
      "mod.card5Title": "Built-in JP Locale Layer (28 Hooks)",
      "mod.card5Text":
        "Auto-detects Shift-JIS / CP932 games and applies synchronous early IAT patches plus 28 MinHook detours backed by dynamic Win32 TlsAlloc — no external locale emulator required.",
      "mod.card6Title": "Safe Isolation & Portable Tooling",
      "mod.card6Text":
        "Four launch modes (OEP, Proxy DLL, PID attach, Wait External), WOLF save isolation, portable save backups, auto-disconnect on game exit, and optional LAN WebUI remote control.",

      "ai.eyebrow": "Realtime AI Translation",
      "ai.title": "From Offline Pre-Translation to Live In-Game AI Fallback",
      "ai.desc":
        "A dual-stage pipeline built for indie games: extract, prune, and batch-translate scripts in the workbench, then let the in-game realtime bar translate unseen lines on the fly.",
      "ai.step1Badge": "STEP 01 · Extract & Prune",
      "ai.step1Title": "Engine-Aware Extraction & Denoising",
      "ai.step1Text":
        "Extracts offline scripts (.rpyc PyExpr, quote-aware Tyrano .ks, Ruby Marshal) and encrypted SRPG Studio data.dts at runtime, auto-pruning technical keys and garbled entries while preserving locked lines.",
      "ai.step2Badge": "STEP 02 · Batch Workbench",
      "ai.step2Title": "Multi-Provider AI & Term Glossary",
      "ai.step2Text":
        "Supports OpenAI-compatible, native Google Gemini, native Anthropic Claude, and custom endpoints with Windows DPAPI key encryption, prompt presets, glossaries, single-line re-translation, and lock protection.",
      "ai.step3Badge": "STEP 03 · Live Fallback",
      "ai.step3Title": "Three-Mode In-Game Realtime Bar",
      "ai.step3Text":
        "Hooks dialogue boxes, choices, Bitmaps, and window titles for seamless replacement. Newly encountered lines missing from your local dictionary can be sent to AI on the fly and saved back.",
      "ai.modeOff": "Off",
      "ai.modeLocal": "Local Dict (Auto-Capture)",
      "ai.modeHybrid": "Local + Live AI Fallback",
      "ai.feat1Title": "Multi-Format Import & Export",
      "ai.feat1Text":
        "Import and export ManualTransFile.json, full Project JSON, CSV, and TXT, automatically using your project name as the default export filename.",
      "ai.feat2Title": "Bilingual Glossary UI Assist",
      "ai.feat2Text":
        "Attach an external ManualTransFile.json glossary to display bilingual labels inside the modifier UI for items, skills, and variables without altering game text.",

      "engines.eyebrow": "Engine Compatibility Matrix",
      "engines.title": "7 Supported Indie Game Engines",
      "engines.desc":
        "v0.2.5 provides full runtime modification across 7 engines, with text extraction and realtime AI translation active on 5 of them.",
      "engines.thEngine": "Engine",
      "engines.thMod": "Runtime Modding",
      "engines.thTrans": "Extraction & Live AI",
      "engines.thNote": "Architecture & Notes",
      "engines.statusModOk": "Full Support",
      "engines.statusTransOk": "Active (Live AI)",
      "engines.statusTransRuntime": "Active (Runtime extract if encrypted)",
      "engines.statusTransMasked": "Masked (Modding OK)",

      "engines.mvmzName": "RPG Maker MV / MZ",
      "engines.mvmzNote": "OEP main.js redirect + CDP dual channel; filters dev plugins & technical param keys",
      "engines.rgssName": "RPG Maker XP / VX / VX Ace",
      "engines.rgssNote": "Dependency-free Rust hook + Ruby bridge; supports .vxdata packed DLLs & Window_Base/Bitmap",
      "engines.tyranoName": "TyranoScript / Electron",
      "engines.tyranoNote": "Auto CDP attach; quote-aware .ks extraction (incl. app.asar) & scenario label jumping",
      "engines.renpyName": "Ren'Py (7.x / 8.x)",
      "engines.renpyNote": "Native Python 2.7/3.x C API hook; extracts .rpy/.rpyc (PyExpr) & syncs window title translation",
      "engines.srpgName": "SRPG Studio",
      "engines.srpgNote": "Native IActiveScript JScript/COM bridge; static scan or runtime extraction for encrypted data.dts",
      "engines.wolfName": "WOLF RPG Editor (2.x / 3.x)",
      "engines.wolfNote": "External JSON AOB attach + official runtime download & save isolation; translation masked",
      "engines.krkrName": "KiriKiri 2 / KiriKiri Z",
      "engines.krkrNote": "Native TJS2 iTVPFunctionExporter bridge & eval console; translation temporarily masked",

      "limits.title": "Known Limitations & Recommendations",
      "limits.item1":
        "WOLF RPG and KiriKiri 2/Z text extraction and live translation are currently masked in v0.2.5 (memory modification works normally).",
      "limits.item2":
        "Encrypted archives such as SRPG Studio data.dts cannot be read offline; click Launch & Inject first, then run Extract Game Text.",
      "limits.item3":
        "Local + Live AI Fallback speed depends on network latency and API rate limits; batch pre-translation in the workbench is recommended for long scripts.",
      "limits.item4":
        "Text baked into PNG/CG images cannot be translated via text hooks, and tight fixed-width UI boxes may wrap or clip longer translations.",

      "dl.eyebrow": "Download & Quick Start",
      "dl.title": "Download Portable Build & Start in 3 Steps",
      "dl.desc":
        "Synced with the latest GitHub Release, bundling both x64 and x86 injectors, native hooks, and engine agents.",
      "dl.btnPrimary": "Download Windows Portable ZIP",
      "dl.btnRelease": "View Release Notes",
      "dl.pillVersionPrefix": "Version: ",
      "dl.pillSizePrefix": "Size: ",
      "dl.pillSizeFallback": "~35–45 MB (x64+x86)",
      "dl.pillDatePrefix": "Released: ",
      "dl.req": "Requirements: Windows 10 / 11 (64-bit & 32-bit games) · Extract to a writable, non-protected folder",
      "dl.step1Title": "Download & Extract",
      "dl.step1Text": "Extract the portable ZIP into any writable directory (avoid Program Files) and launch gemikami-atelier.exe.",
      "dl.step2Title": "Add & Launch Game",
      "dl.step2Text": "Click Select Game (.exe) or drag & drop Game.exe / GamePro.exe, toggle JP Locale if needed, and click Launch & Inject.",
      "dl.step3Title": "Mod or Translate Live",
      "dl.step3Text": "Once attached, edit stats in the Modding Workbench or pre-translate and enable the in-game Realtime AI Translation bar.",

      "footer.docsTitle": "Documentation & Source",
      "footer.docArch": "Architecture (01)",
      "footer.docProto": "IPC Protocol (02)",
      "footer.docAdapters": "Engine Matrix (03)",
      "footer.docUi": "Roadmap (04)",
      "footer.license":
        "Licensed under GNU General Public License v3.0 (GPL-3.0). Strictly clean-room: zero proprietary binaries or closed-source engine runtimes included.",
      "footer.iconCreditPrefix": "App Icon Attribution: Adapted from the dynamic Gemini character created by ",
      "footer.iconCreditAuthor": "ZipZipPipe",
      "footer.iconCreditSuffix":
        ", used solely as the non-commercial open-source identifier of this project; all original character rights belong to the creator."
    },

    ja: {
      "meta.title": "Gemikami Atelier（基米神工坊）— マルチエンジン改造＆リアルタイムAI翻訳",
      "meta.description":
        "RPGツクール、WOLF RPG、ティラノスクリプト、Ren'Py、吉里吉里、SRPG Studio に対応したクリーンルーム設計のオープンソースゲーム改造＆リアルタイムAI翻訳スタジオ。",

      "skip.content": "本文へスキップ",
      "brand.name": "Gemikami Atelier",
      "brand.sub": "基米神工坊 · GPL-3.0",
      "nav.overview": "概要",
      "nav.modding": "メモリ改造",
      "nav.translation": "AI翻訳",
      "nav.engines": "対応エンジン",
      "nav.download": "ダウンロード",
      "nav.menuAria": "ナビゲーションメニューを切り替え",
      "theme.aria": "カラーテーマを切り替え",
      "theme.system": "システム設定",
      "theme.light": "星光朝霧（ライト）",
      "theme.dark": "星夜工房（ダーク）",
      "lang.aria": "言語を切り替え",

      "hero.badgeVersion": "最新リリース v0.2.5",
      "hero.badgeClean": "クリーンルーム GPL-3.0",
      "hero.titleLine1": "マルチエンジン対応",
      "hero.titleAccent": "実行時改造 & リアルタイムAI翻訳",
      "hero.subtitle":
        "Tauri v2（Rust + Vue 3）で構築されたクリーンルーム・オープンソーススタジオ。Windows x86 / x64 同人ゲームに直接インジェクトし、パラメータ改造・内蔵日本語ロケール互換・ゲーム内リアルタイムAI翻訳を一括提供します。",
      "hero.ctaDownload": "Windows ポータブル版を入手",
      "hero.ctaGithub": "GitHub リポジトリ",
      "hero.metaOs": "Windows 10 / 11 (x64 & x86)",
      "hero.metaIpc": "Named Pipe JSON-RPC 2.0",
      "hero.metaPortable": "解凍するだけ・インストール不要",

      "showcase.pill1": "7大エンジン改造に対応",
      "showcase.pill2": "5大エンジンリアルタイムAI翻訳",
      "showcase.pill3": "28項目の日本語ロケールHook内蔵",
      "showcase.pill4": "x86 / x64 両アーキテクチャ対応",

      "mod.eyebrow": "Runtime Modification",
      "mod.title": "エンジン能力に応じた実行時改造ワークスペース",
      "mod.desc":
        "外部AOBパターン、ネイティブ C API / Ruby / TJS2 / JScript ブリッジ、CDP デバッグ経路を通じて動作中メモリへ直接アクセス。Named Pipe 通信によりローカルプロキシ干渉を回避します。",
      "mod.card1Title": "ホーム＆バトル制御",
      "mod.card1Text":
        "所持金編集、無敵モード（HP/MP/TP上限固定や任意値）、エンカウント無効、すり抜け、移動/ゲーム倍速、シーン移動、ワンクリック戦闘勝利・逃走。",
      "mod.card2Title": "アクター・パーティ・所持品",
      "mod.card2Text":
        "HP/MP/TP・レベル・経験値・8種基礎能力と成長加算（paramPlus）・スキル・装備スロット編集、アイテム/武器/防具検索および全解放に対応。",
      "mod.card3Title": "スイッチ・変数・マップイベント",
      "mod.card3Text":
        "グローバルスイッチ・変数・セルフスイッチを一括検索＆編集。マップイベント指令の確認、座標テレポート、コモンイベント実行が可能です。",
      "mod.card4Title": "データ閲覧＆マルチモード固定",
      "mod.card4Text":
        "JSON ツリー閲覧とスクリプト評価コンソール（Python / TJS2 / JScript）を搭載。完全一致（exact）/ 下限（min）/ 上限（max）ロックとプリセット保存に対応。",
      "mod.card5Title": "内蔵日本語ロケール互換層（28 Hook）",
      "mod.card5Text":
        "Shift-JIS / CP932 ゲームを自動判定し、DllMain で早期 IAT パッチと 28 個の MinHook（動的 Win32 TlsAlloc 採用）を適用。外部ツール不要で文字化け・クラッシュを防止します。",
      "mod.card6Title": "安全な分離とポータブル補助機能",
      "mod.card6Text":
        "OEP / Proxy DLL / PID アタッチ / 外部待機 の4注入モード、WOLF セーブ分離、バックアップ、ゲーム終了時自動切断、オプションの LAN WebUI リモコンを備えています。",

      "ai.eyebrow": "Realtime AI Translation",
      "ai.title": "事前バッチ翻訳からゲーム内リアルタイム補完までの一貫パイプライン",
      "ai.desc":
        "同人ゲーム向けの二段階翻訳ワークフロー：ワークベンチでテキストを抽出・整理・一括翻訳し、プレイ中に未登録の新規セリフへ遭遇した際はその場で AI 補完翻訳して辞書へ保存します。",
      "ai.step1Badge": "STEP 01 · 抽出＆クレンジング",
      "ai.step1Title": "エンジン別高精度抽出と自動ノイズ除去",
      "ai.step1Text":
        ".rpyc（PyExpr）、引用符対応 Tyrano .ks、Ruby Marshal の静的抽出に加え、暗号化済み SRPG Studio data.dts の実行時抽出に対応。ロック済み項目を保護した「テキスト全消去」も搭載。",
      "ai.step2Badge": "STEP 02 · 一括事前翻訳",
      "ai.step2Title": "マルチAIプロバイダー＆用語集連携",
      "ai.step2Text":
        "OpenAI互換・Google Gemini・Anthropic Claude・カスタムエンドポイントに対応し、APIキーは Windows DPAPI でローカル暗号化。プロンプト設定、用語集、単行再翻訳、ロック保護を備えます。",
      "ai.step3Badge": "STEP 03 · リアルタイム補完",
      "ai.step3Title": "ゲーム内3モード・リアルタイム翻訳バー",
      "ai.step3Text":
        "メッセージ枠・選択肢・Bitmap・ウィンドウタイトルを Hook して即時置換。ローカル辞書にない新規テキストは自動で AI 補完翻訳し辞書に追記されます。",
      "ai.modeOff": "翻訳オフ",
      "ai.modeLocal": "ローカル辞書（自動収集）",
      "ai.modeHybrid": "ローカル + リアルタイムAI補完",
      "ai.feat1Title": "多様なフォーマット入出力",
      "ai.feat1Text":
        "ManualTransFile.json、完全プロジェクト JSON、CSV、TXT のインポート/エクスポートに対応。書き出しファイル名はプロジェクト名が自動設定されます。",
      "ai.feat2Title": "二言語用語集 UI サポート",
      "ai.feat2Text":
        "外部 ManualTransFile.json を設定することで、ゲーム本編を改変せずに改造ツール UI 上のアイテム・スキル・変数名のみを二言語表示できます。",

      "engines.eyebrow": "Engine Compatibility Matrix",
      "engines.title": "7大ゲームエンジン対応マトリクス",
      "engines.desc":
        "v0.2.5 では 7 エンジンすべてでメモリ改造に対応し、そのうち 5 エンジンでテキスト抽出およびリアルタイム AI 翻訳を利用できます。",
      "engines.thEngine": "エンジン名",
      "engines.thMod": "実行時改造",
      "engines.thTrans": "抽出＆リアルタイムAI翻訳",
      "engines.thNote": "実装方式と補足",
      "engines.statusModOk": "完全対応",
      "engines.statusTransOk": "利用可能（リアルタイムAI）",
      "engines.statusTransRuntime": "利用可能（暗号化時は実行時抽出）",
      "engines.statusTransMasked": "一時無効化（改造のみ利用可）",

      "engines.mvmzName": "RPG Maker MV / MZ",
      "engines.mvmzNote": "OEP main.js リダイレクト + CDP 二重経路；開発用プラグインと技術キーを除外",
      "engines.rgssName": "RPG Maker XP / VX / VX Ace",
      "engines.rgssNote": "独自無依存 Rust Hook + Ruby ブリッジ；.vxdata 圧縮 DLL と Window_Base/Bitmap 描画に対応",
      "engines.tyranoName": "TyranoScript / Electron",
      "engines.tyranoNote": "自動 CDP 接続；引用符対応 .ks 抽出（app.asar 展開含む）＆ラベルジャンプ対応",
      "engines.renpyName": "Ren'Py (7.x / 8.x)",
      "engines.renpyNote": "ネイティブ Python 2.7/3.x C API Hook；.rpy/.rpyc (PyExpr) 抽出＆タイトル同期翻訳",
      "engines.srpgName": "SRPG Studio",
      "engines.srpgNote": "ネイティブ IActiveScript JScript/COM ブリッジ；暗号化 data.dts は起動後に実行時抽出",
      "engines.wolfName": "WOLF RPG Editor (2.x / 3.x)",
      "engines.wolfNote": "外部 JSON AOB 直結＋公式ランタイム自動取得・セーブ分離；翻訳は描画不具合のため一時停止",
      "engines.krkrName": "KiriKiri 2 / KiriKiri Z",
      "engines.krkrNote": "ネイティブ TJS2 iTVPFunctionExporter ブリッジ＆評価コンソール；翻訳は一時停止中",

      "limits.title": "既知の制限事項と推奨運用",
      "limits.item1":
        "WOLF RPG および吉里吉里 2/Z のテキスト抽出・リアルタイム翻訳機能は v0.2.5 で一時無効化されています（メモリ改造機能は通常通り利用可能です）。",
      "limits.item2":
        "SRPG Studio の暗号化 data.dts 等はオフライン解析できないため、先に「起動して注入」を実行してから「ゲームテキスト抽出」を行ってください。",
      "limits.item3":
        "「ローカル + リアルタイムAI補完」の応答速度は通信環境と API レート制限に依存するため、長編シナリオはワークベンチでの事前一括翻訳を推奨します。",
      "limits.item4":
        "PNG/CG 画像内に直接描かれた文字は Hook 翻訳できません。また固定幅のテキスト枠では長い訳文が改行・見切れを起こす場合があります。",

      "dl.eyebrow": "Download & Quick Start",
      "dl.title": "ポータブル版を入手して 3 ステップで開始",
      "dl.desc":
        "GitHub Releases の最新安定ビルドと連動し、x64 / x86 両対応インジェクタと各エンジンエージェントを同梱しています。",
      "dl.btnPrimary": "Windows ポータブル ZIP をダウンロード",
      "dl.btnRelease": "リリースノートを見る",
      "dl.pillVersionPrefix": "バージョン: ",
      "dl.pillSizePrefix": "サイズ: ",
      "dl.pillSizeFallback": "約 35–45 MB (x64+x86)",
      "dl.pillDatePrefix": "公開日: ",
      "dl.req": "動作環境: Windows 10 / 11（64bit・32bit ゲーム対応）· 書き込み可能なフォルダへ展開してください",
      "dl.step1Title": "ダウンロード＆解凍",
      "dl.step1Text": "ZIP を書き込み可能な任意フォルダへ展開し（Program Files 等は非推奨）、gemikami-atelier.exe を起動します。",
      "dl.step2Title": "ゲームを追加して起動",
      "dl.step2Text": "「ゲーム (.exe) を選択」または Game.exe をドラッグ＆ドロップし、必要に応じ日本語ロケールを有効化して「起動して注入」をクリックします。",
      "dl.step3Title": "改造またはリアルタイムAI翻訳",
      "dl.step3Text": "接続完了後、改造ワークスペースで数値編集を行うか、AI翻訳ワークベンチで事前翻訳・ゲーム内リアルタイム補完を有効化します。",

      "footer.docsTitle": "技術ドキュメント・ソース",
      "footer.docArch": "システム構成 (01)",
      "footer.docProto": "IPC 仕様 (02)",
      "footer.docAdapters": "対応マトリクス (03)",
      "footer.docUi": "ロードマップ (04)",
      "footer.license":
        "本プロジェクトは GNU General Public License v3.0 (GPL-3.0) で公開されています。厳格なクリーンルーム実装を採用し、プロプライエタリなバイナリは一切含みません。",
      "footer.iconCreditPrefix": "アプリアイコンについて：",
      "footer.iconCreditAuthor": "ZipZipPipe",
      "footer.iconCreditSuffix":
        " 氏制作の Gemini キャラクターを非商用オープンソースプロジェクトの識別子として改変使用しています。原著作物の権利は原著作者に帰属します。"
    }
  };

  function getStored(key) {
    try {
      return window.localStorage.getItem(key);
    } catch {
      return null;
    }
  }

  function setStored(key, value) {
    try {
      window.localStorage.setItem(key, value);
    } catch {
      // Ignore storage quota/privacy-mode errors
    }
  }

  function resolveThemeMode(mode) {
    if (mode === "light" || mode === "dark") return mode;
    const prefersLight =
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-color-scheme: light)").matches;
    return prefersLight ? "light" : "dark";
  }

  function applyTheme(mode) {
    const normalized = mode === "light" || mode === "dark" || mode === "system" ? mode : "dark";
    const resolved = resolveThemeMode(normalized);
    const root = document.documentElement;
    root.classList.remove("light", "dark");
    root.classList.add(resolved);
    root.setAttribute("data-theme-mode", normalized);
    setStored(THEME_KEY, normalized);

    document.querySelectorAll("[data-theme-btn]").forEach((btn) => {
      const isActive = btn.getAttribute("data-theme-btn") === normalized;
      btn.classList.toggle("is-active", isActive);
      btn.setAttribute("aria-pressed", String(isActive));
    });

    const themeMeta = document.querySelector('meta[name="theme-color"]');
    if (themeMeta) {
      themeMeta.setAttribute("content", resolved === "light" ? "#f5f3fc" : "#0b1022");
    }
  }

  function detectInitialLang() {
    const params = new URLSearchParams(window.location.search);
    const queryLang = params.get("lang");
    if (queryLang && I18N[queryLang]) return queryLang;

    const saved = getStored(LANG_KEY);
    if (saved && I18N[saved]) return saved;

    return "zh-CN";
  }

  function applyLang(lang) {
    const dict = I18N[lang] || I18N["zh-CN"];
    const resolvedLang = I18N[lang] ? lang : "zh-CN";

    document.documentElement.lang = resolvedLang;
    setStored(LANG_KEY, resolvedLang);

    if (dict["meta.title"]) {
      document.title = dict["meta.title"];
    }
    const metaDesc = document.querySelector('meta[name="description"]');
    if (metaDesc && dict["meta.description"]) {
      metaDesc.setAttribute("content", dict["meta.description"]);
    }

    document.querySelectorAll("[data-i18n]").forEach((el) => {
      const key = el.getAttribute("data-i18n");
      if (key && Object.prototype.hasOwnProperty.call(dict, key)) {
        el.textContent = dict[key];
      }
    });

    document.querySelectorAll("[data-i18n-aria]").forEach((el) => {
      const key = el.getAttribute("data-i18n-aria");
      if (key && Object.prototype.hasOwnProperty.call(dict, key)) {
        el.setAttribute("aria-label", dict[key]);
      }
    });

    document.querySelectorAll("[data-i18n-title]").forEach((el) => {
      const key = el.getAttribute("data-i18n-title");
      if (key && Object.prototype.hasOwnProperty.call(dict, key)) {
        el.setAttribute("title", dict[key]);
      }
    });

    document.querySelectorAll("[data-i18n-label]").forEach((el) => {
      const key = el.getAttribute("data-i18n-label");
      if (key && Object.prototype.hasOwnProperty.call(dict, key)) {
        el.setAttribute("data-label", dict[key]);
      }
    });

    document.querySelectorAll("[data-lang-btn]").forEach((btn) => {
      const isActive = btn.getAttribute("data-lang-btn") === resolvedLang;
      btn.classList.toggle("is-active", isActive);
      btn.setAttribute("aria-pressed", String(isActive));
    });

    const releaseState = window.__GEMIKAMI_RELEASE__;
    if (releaseState) {
      renderReleaseInfo(releaseState, resolvedLang);
    }

    try {
      const url = new URL(window.location.href);
      if (resolvedLang === "zh-CN") {
        url.searchParams.delete("lang");
      } else {
        url.searchParams.set("lang", resolvedLang);
      }
      window.history.replaceState({}, "", url.toString());
    } catch {
      // Ignore history errors on file:// origins
    }
  }

  function renderReleaseInfo(release, lang) {
    const dict = I18N[lang] || I18N["zh-CN"];
    const version = release.tag || FALLBACK_VERSION;
    const downloadUrl = release.zipUrl || FALLBACK_ZIP_URL;
    const assetName = release.assetName || FALLBACK_ASSET_NAME;
    const dateText = release.publishedDate || FALLBACK_DATE;
    const sizeText = release.sizeMb
      ? `${release.sizeMb} MB`
      : dict["dl.pillSizeFallback"];

    const badgeEl = document.getElementById("hero-version-badge");
    if (badgeEl) {
      if (lang === "en") badgeEl.textContent = `Latest Release ${version}`;
      else if (lang === "ja") badgeEl.textContent = `最新リリース ${version}`;
      else badgeEl.textContent = `最新版本 ${version}`;
    }

    const verEl = document.getElementById("dl-version-value");
    if (verEl) verEl.textContent = version;

    const sizeEl = document.getElementById("dl-size-value");
    if (sizeEl) sizeEl.textContent = sizeText;

    const dateEl = document.getElementById("dl-date-value");
    if (dateEl) dateEl.textContent = dateText;

    const assetEl = document.getElementById("dl-asset-name");
    if (assetEl) assetEl.textContent = assetName;

    ["hero-download-btn", "dl-primary-btn"].forEach((id) => {
      const btn = document.getElementById(id);
      if (btn) btn.setAttribute("href", downloadUrl);
    });

    const notesBtn = document.getElementById("dl-release-notes-btn");
    if (notesBtn && release.htmlUrl) {
      notesBtn.setAttribute("href", release.htmlUrl);
    }
  }

  async function hydrateLatestRelease() {
    const controller = typeof AbortController !== "undefined" ? new AbortController() : null;
    const timer = controller ? window.setTimeout(() => controller.abort(), 5000) : null;

    try {
      const res = await fetch(REPO_API_LATEST, {
        headers: { Accept: "application/vnd.github+json" },
        signal: controller ? controller.signal : undefined
      });
      if (!res.ok) return;
      const data = await res.json();
      if (!data || !data.tag_name) return;

      const assets = Array.isArray(data.assets) ? data.assets : [];
      const zipAsset =
        assets.find((a) => /windows-x64\.zip$/i.test(a.name || "")) ||
        assets.find((a) => /\.zip$/i.test(a.name || ""));

      const release = {
        tag: data.tag_name,
        htmlUrl: data.html_url || "https://github.com/Mimikami/Gemikami-Atelier/releases",
        zipUrl: zipAsset ? zipAsset.browser_download_url : FALLBACK_ZIP_URL,
        assetName: zipAsset ? zipAsset.name : FALLBACK_ASSET_NAME,
        sizeMb:
          zipAsset && typeof zipAsset.size === "number"
            ? (zipAsset.size / (1024 * 1024)).toFixed(1)
            : null,
        publishedDate: data.published_at ? String(data.published_at).slice(0, 10) : FALLBACK_DATE
      };

      window.__GEMIKAMI_RELEASE__ = release;
      renderReleaseInfo(release, document.documentElement.lang || "zh-CN");
    } catch {
      // Keep static v0.2.5 fallback gracefully
    } finally {
      if (timer) window.clearTimeout(timer);
    }
  }

  function setupMobileMenu() {
    const btn = document.getElementById("mobile-menu-btn");
    const drawer = document.getElementById("mobile-drawer");
    if (!btn || !drawer) return;

    btn.addEventListener("click", () => {
      const open = drawer.classList.toggle("is-open");
      btn.setAttribute("aria-expanded", String(open));
    });

    drawer.querySelectorAll("a").forEach((link) => {
      link.addEventListener("click", () => {
        drawer.classList.remove("is-open");
        btn.setAttribute("aria-expanded", "false");
      });
    });
  }

  function setupScrollReveal() {
    const nodes = document.querySelectorAll(".reveal");
    if (!nodes.length) return;

    if (
      typeof IntersectionObserver === "undefined" ||
      (typeof window.matchMedia === "function" &&
        window.matchMedia("(prefers-reduced-motion: reduce)").matches)
    ) {
      nodes.forEach((n) => n.classList.add("is-visible"));
      return;
    }

    const observer = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (entry.isIntersecting) {
            entry.target.classList.add("is-visible");
            observer.unobserve(entry.target);
          }
        });
      },
      { threshold: 0.08, rootMargin: "0px 0px -24px 0px" }
    );

    nodes.forEach((n) => observer.observe(n));
  }

  function init() {
    const initialTheme = getStored(THEME_KEY) || "dark";
    applyTheme(initialTheme);

    if (typeof window.matchMedia === "function") {
      const media = window.matchMedia("(prefers-color-scheme: light)");
      const onMediaChange = () => {
        if ((getStored(THEME_KEY) || "dark") === "system") {
          applyTheme("system");
        }
      };
      if (typeof media.addEventListener === "function") {
        media.addEventListener("change", onMediaChange);
      }
    }

    document.querySelectorAll("[data-theme-btn]").forEach((btn) => {
      btn.addEventListener("click", () => {
        applyTheme(btn.getAttribute("data-theme-btn") || "dark");
      });
    });

    document.querySelectorAll("[data-lang-btn]").forEach((btn) => {
      btn.addEventListener("click", () => {
        applyLang(btn.getAttribute("data-lang-btn") || "zh-CN");
      });
    });

    applyLang(detectInitialLang());
    setupMobileMenu();
    setupScrollReveal();
    hydrateLatestRelease();
  }

  if (typeof window !== "undefined" && typeof document !== "undefined") {
    if (document.readyState === "loading") {
      document.addEventListener("DOMContentLoaded", init);
    } else {
      init();
    }
  }

  if (typeof module !== "undefined" && module.exports) {
    module.exports = { I18N };
  }
})();
