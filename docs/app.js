(() => {
  "use strict";

  const THEME_KEY = "gemikami.docs.theme";
  const LANG_KEY = "gemikami.docs.lang";
  const REPO_API_LATEST = "https://api.github.com/repos/Mimikami/Gemikami-Atelier/releases/latest";
  const FALLBACK_VERSION = "v0.3.1";
  const FALLBACK_ZIP_URL =
    "https://github.com/Mimikami/Gemikami-Atelier/releases/download/v0.3.1/Gemikami-Atelier-v0.3.1-windows-x64.zip";
  const FALLBACK_ASSET_NAME = "Gemikami-Atelier-v0.3.1-windows-x64.zip";
  const FALLBACK_DATE = "2026-12-22";

  const I18N = {
    "zh-CN": {
      "meta.title": "Gemikami Atelier（基米神工坊）— 多引擎游戏修改与实时 AI 翻译",
      "meta.description":
        "开源免费的多引擎同人游戏修改器与实时 AI 翻译工具，支持 RPG Maker、WOLF RPG、TyranoScript、Ren'Py、KiriKiri、SRPG Studio，Windows 解压即用。",

      "skip.content": "跳到正文内容",
      "brand.name": "Gemikami Atelier",
      "brand.sub": "基米神工坊 · GPL-3.0",
      "nav.overview": "概览",
      "nav.modding": "游戏修改",
      "nav.translation": "AI 翻译",
      "nav.unpacker": "智能解压",
      "nav.engines": "支持引擎",
      "nav.download": "下载",
      "nav.menuAria": "切换导航菜单",
      "theme.aria": "切换外观主题",
      "theme.system": "跟随系统",
      "theme.light": "浅色模式",
      "theme.dark": "深色模式",
      "lang.aria": "切换界面语言",

      "hero.badgeVersion": "最新版本 v0.3.1",
      "hero.badgeClean": "免费开源 · GPL-3.0",
      "hero.titleLine1": "基米神工坊",
      "hero.titleAccent": "多引擎游戏修改 × 实时 AI 翻译",
      "hero.subtitle":
        "一款免费开源的 Windows 便携工具。无需修改游戏原文件，即可在游玩时随时调整角色属性、道具与剧情开关，自带日区防乱码、游戏内实时 AI 翻译与多层智能解压。",
      "hero.ctaDownload": "下载 Windows 便携版",
      "hero.ctaGithub": "查看 GitHub 仓库",
      "hero.metaOs": "Windows 10 / 11（支持 32/64 位游戏）",
      "hero.metaSafe": "不改动游戏原文件",
      "hero.metaPortable": "解压即用 · 免安装",

      "showcase.pill1": "7 款主流引擎修改",
      "showcase.pill2": "5 款引擎实时 AI 翻译",
      "showcase.pill3": "内置日区防乱码",
      "showcase.pill4": "多层智能解压 · 开箱即用",

      "mod.eyebrow": "游戏修改",
      "mod.title": "边玩边改，轻松掌控游戏进度",
      "mod.desc":
        "自动识别已支持的同人游戏，只展示当前游戏可用的功能，界面直观，修改即时生效。",
      "mod.card1Title": "金钱、无敌与倍速",
      "mod.card1Text":
        "随时修改所持金，开启无敌模式、不遇敌、穿墙、移动与游戏倍速，还支持一键战斗胜利或撤退。",
      "mod.card2Title": "角色属性与队伍编辑",
      "mod.card2Text":
        "自由调整等级、经验、HP/MP、各项基础属性、已学技能、装备栏位以及当前队伍成员。",
      "mod.card3Title": "道具与装备全图鉴",
      "mod.card3Text":
        "快速搜索并增减道具、武器和防具数量，支持一键解锁全图鉴，轻松收集全物品。",
      "mod.card4Title": "开关、变量与地图瞬移",
      "mod.card4Text":
        "搜索并修改剧情开关与数值变量，查看当前地图事件列表、点击坐标瞬移或直接触发事件。",
      "mod.card5Title": "数值锁定与快捷预设",
      "mod.card5Text":
        "支持浏览游戏实时数据，可将数值锁定为固定值、不低于下限或不高于上限，并保存为本地预设。",
      "mod.card6Title": "内置日区防乱码与存档保护",
      "mod.card6Text":
        "无需额外转区工具即可兼容多数日区游戏，避免乱码或闪退；支持自动备份存档、游戏库重命名及损坏配置恢复。",

      "ai.eyebrow": "实时 AI 翻译",
      "ai.title": "先批量精翻，游玩时再由 AI 实时补翻",
      "ai.desc":
        "既能提前将全篇剧情批量翻好，也能在游玩遇到新台词时由 AI 即时翻译并自动存入词库，让外语游戏轻松上手。",
      "ai.step1Badge": "STEP 01 · 一键提取文本",
      "ai.step1Title": "自动提取并过滤杂项",
      "ai.step1Text":
        "一键提取对话、选项、菜单与说明文本（加密游戏也可在启动后自动提取），自动清理无效杂项；清空文本时会自动保留已锁定的译文。",
      "ai.step2Badge": "STEP 02 · 批量 AI 翻译",
      "ai.step2Title": "自由接入主流 AI 模型",
      "ai.step2Text":
        "支持 OpenAI 兼容接口、Google Gemini、Anthropic Claude 及自定义接口（密钥本地加密保存），支持提示词预设、专有术语表、单条重翻与锁定保护。",
      "ai.step3Badge": "STEP 03 · 游戏内实时翻译",
      "ai.step3Title": "三种模式随时切换",
      "ai.step3Text":
        "游玩时实时替换对话框、选项与窗口标题；遇到词库里还没有的新台词会自动发给 AI 补翻并写回本地词库。",
      "ai.modeOff": "关闭翻译",
      "ai.modeLocal": "仅本地译文（自动收录）",
      "ai.modeHybrid": "本地 + 实时 AI 补翻",
      "ai.feat1Title": "多格式导入与导出",
      "ai.feat1Text":
        "支持常用翻译词库、完整工程备份、CSV 与 TXT 格式导入导出，导出时默认使用当前游戏项目名称命名。",
      "ai.feat2Title": "修改器界面双语对照",
      "ai.feat2Text":
        "支持加载外部翻译词库，在修改器界面里同步显示道具、技能与变量的双语名称，不改动游戏内剧情文本。",

      "unpack.eyebrow": "智能解压",
      "unpack.title": "拖入即解压，多层隐藏包也能一路贯穿",
      "unpack.desc":
        "专为常见分卷、伪装与加密压缩包设计，自动识别并逐层解开，解压后可直接扫描加入游戏库。",
      "unpack.card1Title": "多层隐藏与分卷自动识别",
      "unpack.card1Text":
        "支持图片/视频隐写、伪装后缀、常见混淆、加密 .enc 与分卷合并，自动逐层剥离并保护游戏本体文件不被误拆。",
      "unpack.card2Title": "密码字典与就地续解",
      "unpack.card2Text":
        "内置本地密码字典（支持置顶与导入导出）；遇到未命中密码的内层加密包时会就地暂停，输入密码即可继续解进同一目录。",
      "unpack.card3Title": "解压后一键入库",
      "unpack.card3Text":
        "自动记录解压历史，可从结果卡片或历史记录一键扫描文件夹中的游戏主程序并直接加入游戏库。",

      "engines.eyebrow": "支持引擎",
      "engines.title": "7 款主流同人游戏引擎支持一览",
      "engines.desc":
        "当前已支持 7 款主流引擎的游戏修改，其中 5 款同步支持文本提取与游戏内实时 AI 翻译。",
      "engines.thEngine": "引擎名称",
      "engines.thMod": "游戏修改",
      "engines.thTrans": "AI 翻译",
      "engines.statusModOk": "支持",
      "engines.statusTransOk": "支持",
      "engines.statusTransRuntime": "支持（加密版启动后提取）",
      "engines.statusTransUnsupported": "暂不支持",

      "engines.mvmzName": "RPG Maker MV / MZ",
      "engines.rgssName": "RPG Maker XP / VX / VX Ace",
      "engines.tyranoName": "TyranoScript / Electron",
      "engines.renpyName": "Ren'Py (7.x / 8.x)",
      "engines.srpgName": "SRPG Studio",
      "engines.wolfName": "WOLF RPG Editor (2.x / 3.x)",
      "engines.krkrName": "KiriKiri 2 / KiriKiri Z",

      "dl.eyebrow": "下载与上手",
      "dl.title": "立即下载便携版，三步开启基米神工坊",
      "dl.desc":
        "自动获取最新稳定版压缩包，解压即可使用，同时支持 32 位与 64 位游戏。",
      "dl.btnPrimary": "下载 Windows 便携压缩包",
      "dl.btnRelease": "查看更新日志",
      "dl.pillVersionPrefix": "版本：",
      "dl.pillSizePrefix": "大小：",
      "dl.pillSizeFallback": "约 8.7 MB",
      "dl.pillDatePrefix": "发布：",
      "dl.req": "运行环境：Windows 10 / 11（支持 32 位与 64 位游戏）· 请解压至普通可写文件夹（勿放在系统受保护目录）",
      "dl.step1Title": "下载并解压",
      "dl.step1Text": "下载便携版 ZIP 并解压到任意可写目录，双击运行 gemikami-atelier.exe。",
      "dl.step2Title": "添加游戏并启动",
      "dl.step2Text": "点击「选择游戏 (.exe)」或直接把游戏主程序拖进窗口，按需勾选日区兼容后点击「启动并注入」。",
      "dl.step3Title": "开始修改或 AI 翻译",
      "dl.step3Text": "连接成功后即可直接修改各项数值，或在 AI 翻译页提前批量翻译并开启游戏内实时补翻。",

      "footer.sub": "开源 · 免费 · GPL-3.0",
      "footer.licenseLink": "开源协议 (GPL-3.0)",
      "footer.docsLink": "开发文档",
      "footer.license":
        "本项目采用 GNU General Public License v3.0 (GPL-3.0) 开源协议，完全开源免费，仓库内不包含任何游戏文件或第三方闭源程序。",
      "footer.iconCreditPrefix": "应用图标形象声明：改编自 ",
      "footer.iconCreditAuthor": "ZipZipPipe",
      "footer.iconCreditSuffix":
        " 创作的动态 Gemini 形象，仅用于本开源项目非商业软件标识，原形象版权归原作者所有。"
    },

    en: {
      "meta.title": "Gemikami Atelier — Multi-Engine Game Modding & Live AI Translation",
      "meta.description":
        "Free, open-source GPL-3.0 game modifier and realtime AI translation tool for RPG Maker, WOLF RPG, TyranoScript, Ren'Py, KiriKiri, and SRPG Studio on Windows.",

      "skip.content": "Skip to main content",
      "brand.name": "Gemikami Atelier",
      "brand.sub": "Open Source · GPL-3.0",
      "nav.overview": "Overview",
      "nav.modding": "Game Modding",
      "nav.translation": "AI Translation",
      "nav.unpacker": "Unpacker",
      "nav.engines": "Engines",
      "nav.download": "Download",
      "nav.menuAria": "Toggle navigation menu",
      "theme.aria": "Switch color theme",
      "theme.system": "System",
      "theme.light": "Light",
      "theme.dark": "Dark",
      "lang.aria": "Switch language",

      "hero.badgeVersion": "Latest Release v0.3.1",
      "hero.badgeClean": "Free & Open Source · GPL-3.0",
      "hero.titleLine1": "Gemikami Atelier",
      "hero.titleAccent": "Multi-Engine Game Modding & Live AI Translation",
      "hero.subtitle":
        "A free, open-source portable Windows tool. Adjust stats, items, and story switches while playing without altering original game files — with built-in JP locale fix, live AI translation, and multi-layer smart unpacking.",
      "hero.ctaDownload": "Download Windows Portable",
      "hero.ctaGithub": "View on GitHub",
      "hero.metaOs": "Windows 10 / 11 (32-bit & 64-bit games)",
      "hero.metaSafe": "Original Game Files Untouched",
      "hero.metaPortable": "Portable ZIP · Ready to Run",

      "showcase.pill1": "7 Engines for Modding",
      "showcase.pill2": "5 Engines for Live AI Translation",
      "showcase.pill3": "Built-in JP Locale Fix",
      "showcase.pill4": "Smart Multi-Layer Unpacker",

      "mod.eyebrow": "Game Modding",
      "mod.title": "Mod While You Play, Effortlessly",
      "mod.desc":
        "Automatically detects supported indie games and shows only the features available for the current title — clean UI with instant effect.",
      "mod.card1Title": "Money, God Mode & Speed",
      "mod.card1Text":
        "Edit money anytime, toggle God Mode, No Encounters, Walk Through Walls, movement/game speed multipliers, and instant battle win or escape.",
      "mod.card2Title": "Characters & Party Editing",
      "mod.card2Text":
        "Adjust level, EXP, HP/MP, base stats, learned skills, equipment slots, and active party members on the fly.",
      "mod.card3Title": "Items & Equipment Collection",
      "mod.card3Text":
        "Search and adjust quantities for items, weapons, and armors, or unlock the entire collection in one click.",
      "mod.card4Title": "Switches, Variables & Teleport",
      "mod.card4Text":
        "Search and edit story switches and numeric variables, inspect map events, teleport by coordinates, or trigger events directly.",
      "mod.card5Title": "Value Locking & Local Presets",
      "mod.card5Text":
        "Browse live game data, freeze values as exact, minimum, or maximum bounds, and save reusable presets locally.",
      "mod.card6Title": "JP Locale Fix & Save Protection",
      "mod.card6Text":
        "Handles most Japanese games automatically without extra locale emulators to prevent garbled text or crashes, plus save backups, game library renaming, and corrupted-config recovery.",

      "ai.eyebrow": "Live AI Translation",
      "ai.title": "Batch Pre-Translate First, Fill Unseen Lines Live",
      "ai.desc":
        "Pre-translate entire scripts in advance, and let AI translate newly encountered lines live during gameplay and save them back to your dictionary.",
      "ai.step1Badge": "STEP 01 · Extract Text",
      "ai.step1Title": "One-Click Extract & Auto Clean",
      "ai.step1Text":
        "Extract dialogue, choices, menus, and descriptions in one click (encrypted games can also be extracted after launch), auto-filtering junk while keeping locked lines safe when clearing.",
      "ai.step2Badge": "STEP 02 · Batch AI Translate",
      "ai.step2Title": "Connect Your Preferred AI Model",
      "ai.step2Text":
        "Works with OpenAI-compatible APIs, Google Gemini, Anthropic Claude, and custom endpoints (keys encrypted locally), with prompt presets, glossaries, single-line re-translation, and lock protection.",
      "ai.step3Badge": "STEP 03 · In-Game Live Mode",
      "ai.step3Title": "Three Modes Anytime",
      "ai.step3Text":
        "Replaces dialogue, choices, and window titles live while playing. Unseen lines missing from your local dictionary are sent to AI automatically and saved back.",
      "ai.modeOff": "Off",
      "ai.modeLocal": "Local Dict (Auto-Capture)",
      "ai.modeHybrid": "Local + Live AI Fallback",
      "ai.feat1Title": "Multi-Format Import & Export",
      "ai.feat1Text":
        "Import and export standard translation dictionaries, full project backups, CSV, and TXT, automatically naming exports after your game project.",
      "ai.feat2Title": "Bilingual Modifier UI Assist",
      "ai.feat2Text":
        "Load an external translation dictionary to display bilingual item, skill, and variable names inside the modifier UI without changing in-game dialogue.",

      "unpack.eyebrow": "Smart Unpacker",
      "unpack.title": "Drop & Extract — Drill Through Hidden Layers",
      "unpack.desc":
        "Built for split volumes, disguised archives, and encrypted packages. Detects and extracts layer by layer, then scans extracted folders straight into your library.",
      "unpack.card1Title": "Hidden Layers & Split Volumes",
      "unpack.card1Text":
        "Handles image/video steganography, disguised extensions, common obfuscation, encrypted .enc files, and split volumes while protecting game data files from accidental unpacking.",
      "unpack.card2Title": "Password Dictionary & In-Place Resume",
      "unpack.card2Text":
        "Includes a local password dictionary with pinning and import/export. Encrypted inner layers pause in place so you can enter the password and keep extracting into the same folder.",
      "unpack.card3Title": "One-Click Add to Library",
      "unpack.card3Text":
        "Tracks extraction history and lets you scan result cards or past folders to add discovered game executables directly into your library.",

      "engines.eyebrow": "Supported Engines",
      "engines.title": "7 Supported Indie Game Engines",
      "engines.desc":
        "Currently supports game modding across 7 major engines, with text extraction and live AI translation available for 5 of them.",
      "engines.thEngine": "Engine",
      "engines.thMod": "Game Modding",
      "engines.thTrans": "AI Translation",
      "engines.statusModOk": "Supported",
      "engines.statusTransOk": "Supported",
      "engines.statusTransRuntime": "Supported (Extract after launch if encrypted)",
      "engines.statusTransUnsupported": "Not Yet Supported",

      "engines.mvmzName": "RPG Maker MV / MZ",
      "engines.rgssName": "RPG Maker XP / VX / VX Ace",
      "engines.tyranoName": "TyranoScript / Electron",
      "engines.renpyName": "Ren'Py (7.x / 8.x)",
      "engines.srpgName": "SRPG Studio",
      "engines.wolfName": "WOLF RPG Editor (2.x / 3.x)",
      "engines.krkrName": "KiriKiri 2 / KiriKiri Z",

      "dl.eyebrow": "Download & Quick Start",
      "dl.title": "Download Portable Build & Start in 3 Steps",
      "dl.desc":
        "Automatically fetches the latest stable ZIP release, ready to extract and run for both 32-bit and 64-bit games.",
      "dl.btnPrimary": "Download Windows Portable ZIP",
      "dl.btnRelease": "Release Notes",
      "dl.pillVersionPrefix": "Version: ",
      "dl.pillSizePrefix": "Size: ",
      "dl.pillSizeFallback": "~8.7 MB",
      "dl.pillDatePrefix": "Released: ",
      "dl.req": "Requirements: Windows 10 / 11 (32-bit & 64-bit games) · Extract to a normal writable folder (avoid protected system folders)",
      "dl.step1Title": "Download & Extract",
      "dl.step1Text": "Extract the portable ZIP to any writable folder and run gemikami-atelier.exe.",
      "dl.step2Title": "Add & Launch Game",
      "dl.step2Text": "Click Select Game (.exe) or drag & drop the game executable, toggle JP Locale if needed, and click Launch & Inject.",
      "dl.step3Title": "Mod or Translate Live",
      "dl.step3Text": "Once connected, edit stats directly or pre-translate scripts and enable in-game live AI translation.",

      "footer.sub": "Open Source · Free · GPL-3.0",
      "footer.licenseLink": "License (GPL-3.0)",
      "footer.docsLink": "Developer Docs",
      "footer.license":
        "Licensed under GNU General Public License v3.0 (GPL-3.0). Completely free and open source, containing zero proprietary game files or closed-source binaries.",
      "footer.iconCreditPrefix": "App Icon Attribution: Adapted from the dynamic Gemini character created by ",
      "footer.iconCreditAuthor": "ZipZipPipe",
      "footer.iconCreditSuffix":
        ", used solely as the non-commercial open-source identifier of this project; all original character rights belong to the creator."
    },

    ja: {
      "meta.title": "Gemikami Atelier（基米神工坊）— マルチエンジン改造＆リアルタイムAI翻訳",
      "meta.description":
        "RPGツクール、WOLF RPG、ティラノスクリプト、Ren'Py、吉里吉里、SRPG Studio に対応した無料オープンソースのゲーム改造＆リアルタイムAI翻訳ツール。",

      "skip.content": "本文へスキップ",
      "brand.name": "Gemikami Atelier",
      "brand.sub": "基米神工坊 · GPL-3.0",
      "nav.overview": "概要",
      "nav.modding": "ゲーム改造",
      "nav.translation": "AI翻訳",
      "nav.unpacker": "スマート解凍",
      "nav.engines": "対応エンジン",
      "nav.download": "ダウンロード",
      "nav.menuAria": "ナビゲーションメニューを切り替え",
      "theme.aria": "カラーテーマを切り替え",
      "theme.system": "システム",
      "theme.light": "ライト",
      "theme.dark": "ダーク",
      "lang.aria": "言語を切り替え",

      "hero.badgeVersion": "最新リリース v0.3.1",
      "hero.badgeClean": "無料オープンソース · GPL-3.0",
      "hero.titleLine1": "基米神工坊",
      "hero.titleAccent": "マルチエンジン改造 × リアルタイムAI翻訳",
      "hero.subtitle":
        "無料・オープンソースの Windows ポータブルツールです。ゲームの元ファイルを書き換えずにステータスや所持品を調整でき、日本語文字化け対策・リアルタイムAI翻訳・多層スマート解凍を備えています。",
      "hero.ctaDownload": "Windows ポータブル版を入手",
      "hero.ctaGithub": "GitHub リポジトリ",
      "hero.metaOs": "Windows 10 / 11（32bit・64bit ゲーム対応）",
      "hero.metaSafe": "元ファイル無改変",
      "hero.metaPortable": "解凍するだけ・インストール不要",

      "showcase.pill1": "7大エンジン改造対応",
      "showcase.pill2": "5大エンジンリアルタイムAI翻訳",
      "showcase.pill3": "文字化け防止機能内蔵",
      "showcase.pill4": "多層スマート解凍対応",

      "mod.eyebrow": "ゲーム改造",
      "mod.title": "プレイしながら手軽にゲームバランスを調整",
      "mod.desc":
        "対応ゲームを自動判定し、そのゲームで使える機能だけを表示。わかりやすい画面で変更が即座に反映されます。",
      "mod.card1Title": "所持金・無敵・ゲーム倍速",
      "mod.card1Text":
        "所持金の編集、無敵モード、エンカウント無効、すり抜け移動、移動/ゲーム倍速、ワンクリック戦闘勝利・逃走に対応。",
      "mod.card2Title": "キャラ能力・パーティ編集",
      "mod.card2Text":
        "レベル、経験値、HP/MP、基礎ステータス、習得スキル、装備スロット、パーティメンバーを自由に調整できます。",
      "mod.card3Title": "アイテム・装備コンプリート",
      "mod.card3Text":
        "アイテム・武器・防具を検索して数量を増減したり、ワンクリックで全図鑑を解放したりできます。",
      "mod.card4Title": "スイッチ・変数・マップ移動",
      "mod.card4Text":
        "ストーリースイッチや変数を検索して書き換えたり、マップイベントの確認・座標テレポート・イベント実行が可能です。",
      "mod.card5Title": "数値固定＆プリセット保存",
      "mod.card5Text":
        "実行中のゲームデータを確認し、完全一致・下限・上限で数値をロックしたり、プリセットとしてローカル保存できます。",
      "mod.card6Title": "日本語文字化け対策＆セーブ保護",
      "mod.card6Text":
        "外部ロケールツールなしでも多くの日本語ゲームの文字化けやクラッシュを防止。セーブバックアップ、ライブラリ名変更、破損設定の復元に対応します。",

      "ai.eyebrow": "リアルタイムAI翻訳",
      "ai.title": "事前のまとめ翻訳 ＋ プレイ中のAIリアルタイム補完",
      "ai.desc":
        "シナリオをあらかじめ一括翻訳しておくことも、プレイ中に出会った新しいセリフをその場でAI翻訳して辞書に自動保存することもできます。",
      "ai.step1Badge": "STEP 01 · テキスト抽出",
      "ai.step1Title": "ワンクリック抽出＆自動整理",
      "ai.step1Text":
        "会話・選択肢・メニュー・説明文を一括抽出（暗号化ゲームも起動後に抽出可能）。不要な項目を自動除外し、ロック済み訳文を守りながら一括消去できます。",
      "ai.step2Badge": "STEP 02 · AI一括翻訳",
      "ai.step2Title": "主要AIモデルを自由に連携",
      "ai.step2Text":
        "OpenAI互換、Google Gemini、Anthropic Claude、カスタムエンドポイントに対応（APIキーはPC内に暗号化保存）。プロンプト設定や用語集、単行再翻訳、ロック保護を備えます。",
      "ai.step3Badge": "STEP 03 · リアルタイム翻訳",
      "ai.step3Title": "3つのモードをいつでも切替",
      "ai.step3Text":
        "メッセージ欄・選択肢・ウィンドウタイトルをリアルタイムで置換。辞書にない新しいセリフは自動でAI翻訳してローカル辞書に追記します。",
      "ai.modeOff": "翻訳オフ",
      "ai.modeLocal": "ローカル辞書（自動収録）",
      "ai.modeHybrid": "ローカル + リアルタイムAI補完",
      "ai.feat1Title": "多様なフォーマット入出力",
      "ai.feat1Text":
        "一般的な翻訳辞書、完全プロジェクト、CSV、TXTの入出力に対応。書き出しファイル名にはプロジェクト名が自動で設定されます。",
      "ai.feat2Title": "改造画面の二言語表示サポート",
      "ai.feat2Text":
        "外部翻訳辞書を読み込むことで、ゲーム本編を変えずに改造画面上のアイテム・スキル・変数名だけを二言語表示できます。",

      "unpack.eyebrow": "スマート解凍",
      "unpack.title": "ドラッグ＆ドロップで多層隠しアーカイブも一気貫通",
      "unpack.desc":
        "分割・偽装・暗号化ファイルに対応し、自動で各層を識別・展開。解凍後はそのままゲームライブラリへワンクリック登録できます。",
      "unpack.card1Title": "隠し多層・分割アーカイブ自動識別",
      "unpack.card1Text":
        "画像/動画ステガノグラフィ、偽装拡張子、難読化、暗号化 .enc、分割結合に対応。ゲーム本体のデータファイルを誤展開から保護しながら貫通解凍します。",
      "unpack.card2Title": "パスワード辞書＆その場で続行",
      "unpack.card2Text":
        "ピン留め・入出力対応のローカルパスワード辞書を内蔵。辞書にない暗号化内層に遭遇した際は一時停止し、パスワードを入力すれば同じフォルダへそのまま展開を続けられます。",
      "unpack.card3Title": "解凍後にワンクリック登録",
      "unpack.card3Text":
        "解凍履歴を自動記録し、結果カードや履歴からフォルダ内のゲーム実行ファイルをスキャンしてライブラリへ直接追加できます。",

      "engines.eyebrow": "対応エンジン",
      "engines.title": "7大ゲームエンジン対応一覧",
      "engines.desc":
        "現在 7 つの主要ゲームエンジンの改造に対応しており、そのうち 5 つでテキスト抽出およびリアルタイム AI 翻訳を利用できます。",
      "engines.thEngine": "エンジン名",
      "engines.thMod": "ゲーム改造",
      "engines.thTrans": "AI 翻訳",
      "engines.statusModOk": "対応",
      "engines.statusTransOk": "対応",
      "engines.statusTransRuntime": "対応（暗号化版は起動後に抽出）",
      "engines.statusTransUnsupported": "翻訳未対応",

      "engines.mvmzName": "RPG Maker MV / MZ",
      "engines.rgssName": "RPG Maker XP / VX / VX Ace",
      "engines.tyranoName": "TyranoScript / Electron",
      "engines.renpyName": "Ren'Py (7.x / 8.x)",
      "engines.srpgName": "SRPG Studio",
      "engines.wolfName": "WOLF RPG Editor (2.x / 3.x)",
      "engines.krkrName": "KiriKiri 2 / KiriKiri Z",

      "dl.eyebrow": "ダウンロード",
      "dl.title": "ポータブル版を入手して 3 ステップで開始",
      "dl.desc":
        "最新安定版のZIPを自動取得します。解凍するだけで 32bit / 64bit 両方のゲームに対応します。",
      "dl.btnPrimary": "Windows ポータブル ZIP をダウンロード",
      "dl.btnRelease": "更新履歴を見る",
      "dl.pillVersionPrefix": "バージョン: ",
      "dl.pillSizePrefix": "サイズ: ",
      "dl.pillSizeFallback": "約 8.7 MB",
      "dl.pillDatePrefix": "公開日: ",
      "dl.req": "動作環境: Windows 10 / 11（32bit・64bit ゲーム対応）· 通常の書き込み可能なフォルダへ展開してください",
      "dl.step1Title": "ダウンロード＆解凍",
      "dl.step1Text": "ポータブル版 ZIP を書き込み可能なフォルダへ展開し、gemikami-atelier.exe を起動します。",
      "dl.step2Title": "ゲームを追加して起動",
      "dl.step2Text": "「ゲーム (.exe) を選択」または実行ファイルをドラッグ＆ドロップし、必要に応じ日本語ロケールを有効化して起動します。",
      "dl.step3Title": "改造またはAI翻訳を開始",
      "dl.step3Text": "接続後すぐに数値変更や、事前バッチ翻訳・ゲーム内リアルタイムAI補完を利用できます。",

      "footer.sub": "オープンソース · 無料 · GPL-3.0",
      "footer.licenseLink": "ライセンス (GPL-3.0)",
      "footer.docsLink": "開発ドキュメント",
      "footer.license":
        "本プロジェクトは GNU General Public License v3.0 (GPL-3.0) で公開されており、完全無料・オープンソースです。ゲーム本体やプロプライエタリなバイナリは含まれません。",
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
      // Keep static v0.3.1 fallback gracefully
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
