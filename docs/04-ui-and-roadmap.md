# 04 - 前端 UI 设计与开发路线图（UI & Roadmap）

## 1. 前端技术栈与交互原则

- **框架**：Vue 3（`<script setup lang="ts">`）+ TypeScript + Vite + Tailwind CSS + Pinia。
- **国际化（i18n）**：内置 `zh-CN`（简体中文）、`en`（English）、`ja`（日本語）三套语言包，默认跟随系统语言并支持右上角一键切换。
- **大数据量性能**：大型同人 RPG 往往有 2000+ 开关/变量或 1000+ 道具，所有列表页强制使用**虚拟滚动（Virtual Scroller）** + 防抖搜索过滤，保证 60fps 流畅响应。
- **外部词表展示模式**：任何支持词表映射的面板顶部均提供三态切换按钮：**`原文` | `译文` | `双语（译文 / 原文）`**，实时重绘列表名称而不干扰游戏进程。
- **能力驱动渲染**：导航栏与功能按钮严格依据 `session.ready` 返回的 `capabilities` 数组动态显示/隐藏。

---

## 2. 核心页面布局规划

### 2.1 游戏库（Library View）
- **主区域**：卡片/列表双视图切换，支持拖拽 `Game.exe`（或游戏文件夹）直接添加；展示游戏封面/图标、检测到的引擎徽章（如 `RPG Maker MZ · x64`、`WOLF 3.50 · x86`）、上次游玩时间。
- **快捷操作**：一键启动并注入、直接附着已运行进程、打开单款游戏配置抽屉。

### 2.2 单款游戏配置抽屉（Game Config Drawer）
- **引擎设置**：自动识别结果展示，支持手动覆盖引擎类型。
- **注入模式**：四选一单选组（`主动 OEP` / `被动代理 DLL` / `运行时 PID 附着` / `等待外部进程`），若检测到 Enigma Virtual Box 等加壳特征，自动高亮推荐“被动代理 DLL”。
- **外部词表绑定**：选择本地 `ManualTransFile.json`（或自定义 JSON 词表），显示已加载词条数与默认显示模式。
- **WOLF 专属选项**（仅 WOLF 游戏显示）：切换“特征码直连（推荐）”或“使用已导入的官方运行时”，并展示存档隔离目录说明。

### 2.3 修改工作台（Active Session Workspace）
顶部状态栏显示：当前游戏名、引擎版本、IPC 通道状态（`Named Pipe 已连接` / `延迟 <1ms`）、**局域网 WebUI 开关（点击显示二维码与 6 位 PIN）**、紧急断开/卸载代理按钮。

左侧边栏按 `capabilities` 动态展示以下子页面：
1. **概览与战斗（Overview & Battle）**
   - 所持金编辑 + 一键锁定开关。
   - 战斗状态实时指示（`探索中` / `战斗中 · 第 N 回合`）。
   - 战斗开关组：`无敌模式（God Mode）`、`不遇敌（No Encounter）`。
   - 战斗快捷操作：`一键胜利`、`一键逃跑`、`全队完全恢复`。
   - 敌方单位实时列表（战斗中自动展开）：直接修改各敌人当前 HP / MP 或一键削血至 1。
2. **角色与队伍（Actors & Party）**
   - 左侧切换在队/全部角色；右侧分栏编辑 `HP / MP / TP`、`等级 / 经验值`、基础属性（最大 HP/MP、攻防魔敏运）、技能学习列表、状态异常清除、装备槽强制调整。
   - 每个数值旁提供快速锁定按钮（`精确锁` / `不低于锁` / `不高于锁`）。
3. **背包与图鉴（Inventory）**
   - 顶部 Tab 切换 `道具` / `武器` / `防具`，支持“仅显示已拥有”过滤与“全图鉴数量设为 N”批量操作。
4. **开关与变量（Switches & Variables）**
   - 分 Tab 展示 `全局开关`、`全局变量`、`当前地图独立开关`。
   - 支持按 ID 范围跳转、关键字搜索（同时匹配原文、外部词表译文与 ID）、单行开关切换/数值修改及锁定按钮。
5. **WOLF 数据库（WOLF Database，仅 `wolfDb` 能力可见）**
   - 左侧树形切换：`公共变量（CommonVars）`、`可变数据库（CDataBase）`、`用户数据库（UserDB）`、`系统数据库（SysDB）`。
   - 右侧二维表格直接编辑单元格数值，并支持针对特定单元格添加 `LockRule`。
6. **数值锁定中心（Active Locks）**
   - 汇总当前所有生效中的锁定规则，支持单条暂停、修改锁定模式（`exact` / `min` / `max`）或一键清空。

### 2.4 WOLF 官方运行时引导导入向导（Guided Runtime Wizard）
- 在全局设置 → “引擎运行时管理”中提供：
  - **合规说明**：解释为何不内置闭源运行时的原因，以及何种情况（极老 WOLF 版本/特征码未命中）才需要导入。
  - **官方下载引导**：提供官方发布渠道链接与图文步骤（下载压缩包 → 本地导入）。
  - **一键导入与校验**：拖入官方压缩包或文件夹后，自动校验 SHA-256 并归档至 `%APPDATA%/Gemikami Atelier/runtimes/wolf/<ver>/`，更新可用版本列表。

---

## 3. 分阶段开发路线图（Milestones）

### Milestone 0：工程骨架与公共基础设施（预计 1 周）
- **交付内容**：
  - 初始化 Tauri v2 + Rust Cargo Workspace + Vue 3 + Tailwind CSS + CMake（C++20）工程结构。
  - 落地 `okm-protocol`（Rust 类型定义、JSON-RPC 2.0 模型、能力 ID 与错误码常量）。
  - 落地 `okm-hook-runtime`（Windows Named Pipe 客户端、4 字节长度前缀帧封装、`okm_runtime.h` C ABI 导出、共享内存启动配置读写）。
  - 落地 `okm-core` 最小宿主骨架：Named Pipe 服务端、Tauri IPC 命令桥接、三语 i18n 框架。
- **验收标准**：一个最小测试 Hook DLL 注入任意测试进程后，可通过 Named Pipe 与 Tauri UI 完成 `session.ping` 与 `session.ready` 握手。

### Milestone 1：四模式注入器与游戏库探测器（预计 1.5 周）
- **交付内容**：
  - `okm-injector`（同时编译 `x86` 与 `x64`）：实现 `oep`、`pid`、`wait_external` 三种注入模式及提权/错误码诊断。
  - `okm-proxy-dll`（`version.dll` 与 `winmm.dll` 转发代理，`x86` 与 `x64`）：实现 `proxy` 被动注入与“防覆盖游戏自带同名 DLL”安全检查。
  - `okm-core` 游戏库持久化、PE 位数与加壳（Enigma 等）探测、全量 14+ 引擎静态指纹识别器。
  - 外部词表解析器（兼容 `ManualTransFile.json`）与前端游戏库页面。
- **验收标准**：可拖入任意 x86/x64 测试游戏完成引擎识别、配置保存，并稳定用四种模式之一完成注入与进程退出清理。

### Milestone 2：RPG Maker MV/MZ 适配器 + 完整 v1 修改台（预计 2 周）
- **交付内容**：
  - `native/hook-mvmz`（NW.js/V8 与 WebView2 引导注入）+ `mvmz-agent.js`。
  - 完整实现 `currency`、`inventory.*`、`actors.*`、`switches`、`variables`、`selfSwitches`、`locks`（帧内锁）、`battle.*`。
  - Vue 3 完整修改工作台 UI（含虚拟滚动与原文/译文/双语切换）+ 可选局域网 WebUI（Axum + PIN 码）。
- **验收标准**：在多款 MV 与 MZ 实测游戏中跑通全部 v1 数值与战斗修改、帧内锁定无闪烁、手机浏览器通过 LAN WebUI 可遥控修改。

### Milestone 3：RPG Maker XP/VX/VXAce（RGSS）适配器（预计 1.5 周）
- **交付内容**：
  - `crates/okm-hook-rgss`（x86 Rust DLL）：实现 `RGSS10*` / `RGSS20*` / `RGSS30*`（及 `mkxp-z`）探测、`Graphics.update` 主线程安全点 Hook、`RGSSEval`/Ruby C API 队列调度。
  - 适配 XP / VX / VXAce 三代 API 差异，暴露与 MV/MZ 一致的 JSON-RPC 能力集。
- **验收标准**：在 XP、VX、VXAce 各至少 1 款实测游戏中稳定修改金钱、物品、角色、开关变量、战斗无敌/秒杀，无 Ruby 跨线程崩溃。

### Milestone 4：WOLF RPG 适配器与运行时引导导入（预计 2 周）
- **交付内容**：
  - `native/hook-wolf`（C++20 + SafetyHook）+ `signatures/wolf/*.json`（覆盖主流 WOLF 2.2x / 3.x 版本 AOB 特征码）。
  - 实现 `wolfDb`（SysDB / UserDB / CDataBase / CommonVars）、`currency`、`locks`、`battle.godMode`。
  - 实现“官方 WolfRPG 运行时引导下载与导入向导”及 `Save_Gemikami` 存档隔离启动逻辑。
- **验收标准**：仓库零闭源 exe；特征码模式下可直连主流 WOLF 3.x 游戏读写数据库与锁定变量；导入官方运行时后可兜底启动老版本游戏并正确隔离存档。

### Milestone 5：Phase 1 集成测试、文档完善与首个开源发布（预计 1 周）
- **交付内容**：
  - 端到端集成测试（Pipe 稳定性、代理 DLL 清理、加壳游戏回退提示、词表加载性能）。
  - 补充贡献指南（`CONTRIBUTING.md`：如何编写新引擎 Adapter、如何提交 WOLF AOB 签名 PR）。
  - 发布 `v0.1.0`（GPL-3.0）开源 Release（Windows x64 安装包 + 便携包，内置 x86/x64 注入器与 Phase 1 全部 Hook DLL）。
