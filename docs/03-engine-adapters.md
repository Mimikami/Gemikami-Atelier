# 03 - 引擎适配器设计与全量矩阵（Engine Adapters）

## 1. 全量引擎兼容矩阵（14+ 类引擎）

Gemikami Atelier 的适配器接口面向 MTool 所覆盖的全部引擎体系设计，按阶段逐步交付：

| Engine ID | 引擎名称 | 典型指纹特征 | 位数 | Hook 语言 | 运行时桥接机制 | 阶段 | 核心能力方向 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `rm-mvmz` | RPG Maker MV / MZ | `nw.dll` + `www/js/rpg_core.js` 或 `js/rmmz_core.js` | x86 / x64 | C++20 + JS | Hook V8/Chromium 或 WebView2 注入 `mvmz-agent.js` | **Phase 1** | 数值/物品/角色/开关变量/锁/战斗 |
| `rm-rgss` | RPG Maker XP / VX / VXAce | `RGSS10*.dll` / `RGSS20*.dll` / `RGSS30*.dll` / `mkxp-z` | x86 (mkxp 含 x64) | Rust | Hook `Graphics.update` + `RGSSEval` / Ruby C API | **Phase 1** | 数值/物品/角色/开关变量/锁/战斗 |
| `wolf-rpg` | WOLF RPG Editor (2.x / 3.x) | `Data.wolf` / `Data/` + `GuruGuruSMF4.dll` | x86 | C++20 | 主：AOB 特征码直连原版 exe；辅：用户导入官方运行时 | **Phase 1** | 公共变量/SysDB/UserDB/CDataBase/锁/无敌 |
| `renpy` | Ren'Py | `renpy/` 目录 + `python27.dll` / `python3*.dll` | x86 / x64 | C++20 / Python | 注入后 Hook Python C API，执行轻量 Agent 模块 | Phase 2 | `renpy.store` 变量、回滚/跳过、锁 |
| `tyrano-webshell` | TyranoBuilder / VN Maker / WebShell | `nw.dll` / Electron / WebView2 + `tyrano/` | x86 / x64 | C++20 + JS | 复用 V8/WebView2 注入脚本访问 `TYRANO.kag.stat.f` | Phase 2 | 游戏变量 `f`/`sf`、调试跳章 |
| `krkr` | KiriKiri 2 / KiriKiri Z | `*.xp3` + `tvp` / `krkr*.exe` | x86 / x64 | C++20 | Hook `TVPGetFunctionExporter` 获取 TJS2 接口 | Phase 2 | `sf`/`f` 全局变量、脚本求值 |
| `srpg-studio` | SRPG Studio | `data.dts` + `Script/` | x86 | C++20 | 特征码定位内部 JS/V8 引擎或内存结构 | Phase 2 | 单位属性、物品、金钱、开关变量 |
| `rm2k-easyrpg` | RPG Maker 2000 / 2003 | `RPG_RT.exe` + `RPG_RT.ldb` | x86 | C++20 / EasyRPG | 特征码 Hook 原版 `RPG_RT` 或桥接开源 EasyRPG Player | Phase 3 | 金钱、物品、角色、开关变量 |
| `agtk-pgmmv` | Pixel Game Maker MV (AGTK) | Cocos2d-x JS + `data/project.json` | x86 / x64 | C++20 + JS | Hook SpiderMonkey / JSB 上下文 | Phase 3 | `Agtk.variables` / `switches`、HP 锁 |
| `bakin` | RPG Developer Bakin | `.NET` / Native Wrapper + Bakin 资源 | x64 | C# / C++20 | Harmony / .NET Hosting 注入 | Phase 3 | 金钱、道具、角色、事件变量 |
| `unity` | Unity (Mono / IL2CPP) | `UnityPlayer.dll` + `GameAssembly.dll` / `Mono` | x86 / x64 | C++20 + C# | Mono API / IL2CPP 元数据反射读写 | Phase 3 | 通用组件检视与特定游戏模组 |
| `unreal` | Unreal Engine 4 / 5 | `*-Win64-Shipping.exe` + `Content/Paks` | x64 | C++20 | 对接开源 `UE4SS`（MIT）反射 `UObject` / `FProperty` | Phase 3 | 控制台命令、蓝图属性修改 |
| `godot` | Godot 3 / 4 | Godot PCK 头标识 | x86 / x64 | C++20 | 按版本号匹配 GDNative / GDExtension 反射钩子 | Phase 4 | 场景树节点与全局单例属性 |
| `kmy` | Kamiyomi / KMY 系列引擎 | 特定引擎可执行文件与资源包 | x86 / x64 | C++20 / C# | 特征码与托管桥接 | Phase 4 | 变量与数值修改 |

---

## 2. Phase 1 引擎适配器深度设计

### 2.1 `rm-mvmz`（RPG Maker MV / MZ）

#### 探测规则
- 目录存在 `www/js/rpg_core.js`（MV）或 `js/rmmz_core.js`（MZ），或独立封装在 NW.js / WebView2 容器内。
- 通过检测 `package.json` 及主程序架构区分 x86 / x64。

#### 注入与桥接方案
1. **原生引导 DLL（`native/hook-mvmz`）**：
   - **NW.js / Electron 路径**：通过 `okm-hook-runtime` 建立 Named Pipe，Hook Chromium/V8 脚本加载点或调用 DevTools Inspector / `v8::Context` 执行注入脚本 `mvmz-agent.js`。
   - **WebView2 路径**：Hook `ICoreWebView2::AddScriptToExecuteOnDocumentCreated` 注入相同 `mvmz-agent.js`，并通过宿主备用 WebSocket（携带一次性 `authNonce`）直连宿主。
2. **游戏内 JS Agent（`mvmz-agent.js`）**：
   - 轮询等待 `window.$gameParty && window.$dataItems && window.SceneManager` 就绪后发送 `session.ready`。
   - **帧内锁执行**：Hook `SceneManager.updateMain`（或在 MZ `Graphics.app.ticker` 回调中）遍历激活的 `LockRule` 列表，直接钳制目标值。
   - **核心能力映射**：
     - 金钱：`$gameParty._gold`（或 `$gameParty.gainGold`）。
     - 道具/武器/防具：读取 `$dataItems` / `$dataWeapons` / `$dataArmors`，通过 `$gameParty.gainItem(item, delta, false)` 安全增减，避免直接篡改内部 Map 导致 UI 不刷新。
     - 角色：`$gameActors.actor(id)`，修改 `_hp`、`_mp`、`_tp`、`_level`、`_exp`、`addParam`、`learnSkill` / `forgetSkill`、`addState` / `removeState`、`forceChangeEquip`。
     - 开关/变量/独立开关：`$gameSwitches.setValue`、`$gameVariables.setValue`、`$gameSelfSwitches.setValue([mapId, evId, key], val)`。
     - 战斗：
       - 无敌模式：拦截 `Game_Action.prototype.executeHpDamage` 与 `Game_Battler.prototype.gainHp`（对己方角色拦截负值并拦截致死状态 `addState(deathStateId)`）。
       - 必胜/逃跑/战败：调用 `BattleManager.processVictory()` / `processAbort()` / `processDefeat()`。
       - 不遇敌：Hook `Game_Player.prototype.canEncounter` 返回 `false`。
       - 敌方修改：遍历 `$gameTroop.members()` 读写 `_hp` / `_mp`。
   - **冲突保护**：启动时扫描 `$plugins`，若发现已知外部文本替换插件（如 `mtool_translator`、`JtJsonTranslationManager`），上报 `log` 告警提示用户，防止游戏内文本渲染冲突（本工具本身不注入翻译文本，故不影响修改功能）。

---

### 2.2 `rm-rgss`（RPG Maker XP / VX / VXAce）

#### 探测规则
- 读取 `Game.ini` 中的 `Library=` 字段，或直接扫描同目录 `RGSS10*.dll`（XP）、`RGSS202E.dll`/`RGSS20*.dll`（VX）、`RGSS30*.dll`（VXAce）、以及开源替代运行时 `mkxp-z`（Ruby 3.x）。

#### 注入与线程安全桥接（`crates/okm-hook-rgss`）
RGSS 的 Ruby 1.8 / 1.9 虚拟机**严格非线程安全**，绝不可在 Named Pipe 后台线程直接调用 `RGSSEval` 或 Ruby C API！

1. **主线程安全点调度**：
   - 使用 Rust（`retour` / `minhook-rs`）Hook 目标 DLL 的 `Graphics.update`（或底层窗口消息泵 / `RGSSGameMain` 帧回调）。
   - Pipe 后台线程收到 JSON-RPC 请求后，将任务推入 `Mutex<VecDeque<PendingTask>>` 队列并等待 `Condvar` / `oneshot`。
   - 游戏主线程进入 `Graphics.update` 前消费队列任务，执行 `rb_eval_string_protect`（或 `RGSSEval`），并在每帧执行激活的 `LockRule` 钳制，随后将 JSON 结果回传 Pipe 线程。
2. **零网络直连**：
   - 无需在 Ruby 1.8 中折腾 Socket 或 WinSock，所有通信完全由 Rust `okm-hook-runtime` 的 Named Pipe 承载，Ruby 层仅负责读写游戏对象并序列化为 JSON。
3. **XP / VX / VXAce 版本差异表**：

| 维度 | RPG Maker XP (RGSS1) | RPG Maker VX (RGSS2) | RPG Maker VXAce (RGSS3) |
| :--- | :--- | :--- | :--- |
| 数据文件 | `Data/*.rxdata` | `Data/*.rvdata` | `Data/*.rvdata2` |
| 队伍成员 | `$game_party.actors` | `$game_party.members` | `$game_party.members` |
| 物品数据结构 | `gain_item` / `gain_weapon` / `gain_armor` | 同左（合并为 `Item` 基类） | `$game_party.gain_item($data_items[id], n)` |
| 不遇敌 | `$game_system.encounter_disabled` / Hook `encounter_count` | Hook `Game_Player#make_encounter_count` | `$game_system.encounter_disabled` |
| 战斗立即结束 | `$scene.battle_end(0/1/2)` | `$scene.battle_end(0/1/2)` | `BattleManager.battle_end(0/1/2)` |

---

### 2.3 `wolf-rpg`（WOLF RPG Editor 2.x / 3.x）

WOLF RPG 为闭源 C++ 引擎，**严禁在开源仓库中分发任何闭源 `Game.exe` / `GamePro.exe`**。Gemikami Atelier 采用双轨策略：

#### 主方案：净室 AOB 特征码直连（`native/hook-wolf` + `signatures/wolf/*.json`）
- **工作原理**：
  1. 注入游戏原版 `Game.exe`（或 `GamePro.exe`）后，根据 PE 时间戳、区段哈希或内部版本字符串识别 WOLF 版本（如 `2.24`、`3.00`、`3.132`、`3.322`、`3.50`、`3.611`、`3.695`）。
  2. 加载本地 `signatures/wolf/<version_or_generic>.json` 中的 AOB（Array of Bytes）特征码，在模块内存空间扫描定位以下核心结构指针与函数：
     - **系统主循环 Hook 点**（帧同步与锁刷新安全点）
     - **SystemDB / UserDB / CDataBase（可变数据库）** 基址指针与表头偏移
     - **CommonVars（公共变量 / 常规变量）** 与 **SystemVars（系统变量/开关）** 数组指针
     - **金钱与玩家/战斗伤害函数**（用于 `currency` 与 `battle.godMode`）
  3. 对主循环函数挂接 `SafetyHook` Inline Hook，在每帧安全点执行数据库读写与 `LockRule` 钳制。

- **外部签名规则库 Schema（`signatures/wolf/*.json` 示例）**：
```json
{
  "schemaVersion": 1,
  "engine": "wolf-rpg",
  "targetVersion": "3.50",
  "peTimestamp": "0x65A1B2C3",
  "patterns": {
    "mainLoopTick": {
      "aob": "55 8B EC 83 EC ?? 53 56 57 8B F9 E8 ?? ?? ?? ??",
      "offset": 0,
      "type": "direct"
    },
    "dbManagerPtr": {
      "aob": "8B 0D ?? ?? ?? ?? 85 C9 74 ?? 6A 00",
      "offset": 2,
      "type": "deref32"
    },
    "commonVarsBase": {
      "aob": "A1 ?? ?? ?? ?? 8B 04 B0 C3",
      "offset": 1,
      "type": "deref32"
    }
  },
  "offsets": {
    "sysDb": "0x18",
    "userDb": "0x1C",
    "cDataBase": "0x20",
    "goldVarIndex": 0
  }
}
```
> 社区开发者可通过提交新版本 `.json` 签名 PR 扩展支持列表，无需重新编译主程序。

#### 辅助兜底：引导用户下载并导入官方 WolfRPG 运行时
当遇到极老版本、魔改 exe 或尚未收录特征码的 WOLF 游戏时，提供**合规的本地运行时导入机制**：

1. **存储位置**：`%APPDATA%/Gemikami Atelier/runtimes/wolf/<version>/`（绝不随安装包或 Git 仓库分发）。
2. **内置图文引导向导（Guided Import Wizard）**：
   - 程序内明确告知用户：Gemikami Atelier 不包含闭源 WOLF 运行时，如需使用兼容运行时模式，请点击打开 **WOLF RPG Editor 官方发布页（SmokingWOLF 官网 / Vector 官方归档页）** 自行下载对应版本的官方压缩包。
   - 提供两种导入方式：
     - **一键扫描导入**：用户选择下载好的官方 `.zip` 压缩包或已解压目录，Gemikami Atelier 自动提取所需的官方纯净运行时文件（`Game.exe` / `GamePro.exe`、`GuruGuruSMF4.dll` 等）并校验已知官方 SHA-256 指纹。
     - **状态看板**：清晰展示各版本（`2.24` / `3.00` / `3.32` / `3.50` / `3.69` 等）的“已导入 / 未导入”状态。
3. **存档隔离与安全提示**：
   - 当用户通过“导入的官方运行时”启动某款 WOLF 游戏时，参考跨版本存档不兼容风险，自动通过启动参数或目录重定向将存档隔离至游戏目录下的 `Save_Gemikami/`，并在 UI 弹窗明确提示用户：“运行时模式与原版 exe 存档目录已隔离，切回原版 exe 时将读取原 `Save/` 目录”。

---

## 3. Phase 2–4 引擎适配蓝图简述

- **Phase 2（2D / ADV 核心扩展）**：
  - `renpy`：Hook `python27.dll`/`python3*.dll` 中的 `PyRun_SimpleString`，注入纯 Python Agent 模块并连接 Named Pipe（通过 `ctypes` 调用 `okm_runtime.h`），读写 `renpy.store` 全部游戏变量。
  - `tyrano-webshell`：复用 `rm-mvmz` 的 V8 / WebView2 注入管道，替换前端 Agent 为 `tyrano-agent.js`（访问 `TYRANO.kag.stat.f`、`sf`、`tf`）。
  - `krkr`：Hook `TVPGetFunctionExporter` 导出表，调用 TJS2 `ExecScript` 注入桥接对象，读写 `f` / `sf` 并支持后续脚本调试。
  - `srpg-studio`：特征码定位内嵌脚本引擎上下文，暴露单位列表、物品、金钱与全局开关变量。
- **Phase 3（现代 3D / 跨平台引擎 + Linux 支持）**：
  - `unity`：基于 Mono C API（`mono_domain_get` / `mono_assembly_foreach`）与 IL2CPP（`il2cpp_domain_get`）实现通用组件浏览与游戏定制适配器。
  - `unreal`：集成开源 MIT 协议的 `UE4SS` 作为可插拔桥接层，通过 `okm-hook-runtime` 接入同一套 JSON-RPC 协议。
  - `rm2k-easyrpg`、`agtk-pgmmv`、`bakin`：按各自运行时补齐 Adapter；同时在 `okm-core` 落地 `WineProtonLauncher`（Linux/Steam Deck）。
- **Phase 4（移动端与通用兜底）**：
  - `godot`、`kmy` 适配器；Tauri v2 Android 壳 + Winlator 容器桥接；通用进程内存扫描器（`memory.scan`）作为未适配引擎的最后兜底。
