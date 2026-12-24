# 前端界面架构与开发路线

> **文档状态**：已同步至 `v0.3.4` 实际实现。

---

## 1. 前端技术栈与整体布局

- **技术栈**：Vue 3（Composition API）+ TypeScript + Pinia + Tailwind CSS v4 + Lucide Icons，运行在 Tauri v2 桌面容器中。
- **主题与多语言**：
  - 支持 **浅色 / 深色 / 跟随系统** 三种主题模式（左下角提供快捷切换按钮）。
  - 完整支持 **简体中文（`zh-CN`）/ English（`en`）/ 日本語（`ja`）** 三语切换，覆盖设置、游戏库、翻译工作台及全部修改会话标签页。

### 五大核心视图
1. **游戏库（`LibraryView`）**：添加/拖拽 `.exe`、自动探测引擎与架构（x86/x64）、四层降级自动封面获取（DLsite/Steam/本地标题图含 RPGMVP/RGSSAD/RPA/ASAR/VNDB/EXE 图标）与重磨砂毛玻璃多列定宽卡片（390–480px）、封面选择弹窗（含可选同步官方标题）、文件缺失警示与一键重新定位、单游戏专注模式、重命名（同步关联翻译工程名称）、损坏配置恢复提示、配置启动/注入模式（`oep` / `proxy` / `pid` / `wait_external`）、绑定外部词表与启动翻译模式。
2. **修改工作台（`SessionView`）**：
   - 支持多会话切换，每个标签页以 `sessionId` 为基准通过 `:key` 绑定独立实例与 `SessionMeta`，防止切换会话或游戏时状态串线。
   - 按后端上报的 `capabilities` 动态展示标签页：概览与战斗（`OverviewBattleTab`）、背包（`InventoryTab`）、角色（`ActorsTab`）、开关与变量（`SwitchesVarsTab`，支持每页 50/100/200 条分页与筛选）、事件（`MapEventsTab` / `CommonEventsTab`）、数据检查器（`DataInspectorTab`）、WOLF 数据库（`WolfDbTab`）与锁定规则（`LocksTab`，支持预设保存/加载）。
3. **AI 翻译工作台（`TranslationView` / `TranslationWorkbenchTab`）**：
   - 支持按项目名导出/导入 JSON 词表、一键提取游戏文本与清理无效项（保留已锁定条目）、批量预翻、逐条质量警告提示与人工锁定。
   - 实时 AI 翻译支持独立开关与后台队列补翻，并确保人工锁定条目不被覆盖、批量任务取消后不再回写旧项目状态。
4. **智能解压（`UnpackerView`）**：
   - 内含解压工作台（`UnpackWorkbenchTab`）、密码字典（`UnpackDictionaryTab`）与历史/引擎状态（`UnpackHistoryEnginesTab`）三个子页签。
   - 支持多层嵌套隐写/伪装穿透、内层加密就地输入密码续解、以及解压完成后一键扫描加入游戏库。
5. **设置（`SettingsView`）**：配置 AI 提供商（OpenAI 兼容 / Gemini / Anthropic）、模型与并发、界面语言、主题模式、检查更新与便携版自动升级（含 HTTP 代理、加速镜像预设、强制 SHA-256 校验与回滚保护）、诊断日志导出与项目关于信息。

---

## 2. 后续演进路线

- **工程模块化**：逐步拆分体量较大的单文件（如 `hook_wolf.cpp`、`extractor.rs`、`translation.rs`、`mvmz-agent.js`），提升可维护性。
- **自动化验证**：为 7 个已支持引擎补齐可分发的最小烟雾测试夹具与端到端回归测试。
- **更多引擎探索**：在保持现有引擎稳定性的前提下，逐步评估 Unity、RPG Maker 2000/2003 等引擎的运行时修改可行性。
