# 贡献指南（Contributing to Gemikami Atelier / 基米神工坊）

感谢关注 **Gemikami Atelier（基米神工坊）**！本项目遵循 **GPL-3.0** 开源协议，坚持 **净室（Clean-Room）** 实现原则。

## 1. 净室与开源合规原则
- **严禁提交闭源反编译代码或专有二进制文件**：不要向仓库提交任何商业/闭源工具的反编译代码，也不要提交任何游戏的 `.exe`、官方 `WolfRPG` 运行时文件、游戏存档或资源文件。
- **外部特征码 PR 规范**：新增 WOLF RPG 版本支持时，仅在 `signatures/wolf/` 下提交符合 `signatures/wolf/schema.json` 的 JSON 特征码描述文件。

## 2. 本地开发环境与正确构建顺序

前置工具（Windows）：
- **Rust** `1.80+`（需安装 `x86_64-pc-windows-msvc`；构建 32 位游戏 Hook 时需安装 `i686-pc-windows-msvc`）
- **Node.js** `20+` 与 **pnpm**
- **Visual Studio 2022 Build Tools**（Desktop development with C++ + CMake）

> **注意**：`okm-hook-rgss` 需要链接 `native/build-x64/minhook.lib`（或 `native/build-x86/minhook.lib`），首次运行 `cargo test --workspace` 前请先构建前端和 MinHook。

```powershell
# 在 x64 Native Tools Command Prompt for VS 2022（vcvars64.bat）下执行：

# 1. 构建前端资源（Tauri generate_context! 会内嵌 frontend/dist）
pnpm --dir frontend install
pnpm --dir frontend run build

# 2. 构建 C ABI 通信运行时与原生 C++20 Hook（生成 minhook.lib）
cargo build -p okm-hook-runtime --release
cmake -S native -B native/build-x64 -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release
cmake --build native/build-x64

# 3. 运行 Rust 工作区测试与 MV/MZ Agent 端到端测试
cargo test --workspace
node agents/mvmz/mvmz-agent.test.mjs

# 4. 构建桌面端主程序与 x64 注入/Hook
cargo build -p gemikami-atelier -p okm-injector -p okm-hook-rgss --release
```

如需构建 **x86（32 位游戏支持）**，请打开 **x86 Native Tools Command Prompt**（`vcvarsamd64_x86.bat`，勿使用 `vcvars32.bat`）：

```powershell
cargo build -p okm-hook-runtime --release --target i686-pc-windows-msvc
cmake -S native -B native/build-x86 -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release -DOKM_ARCH=x86
cmake --build native/build-x86
cargo build -p okm-injector -p okm-proxy-dll -p okm-hook-rgss --release --target i686-pc-windows-msvc
```

## 3. 常见贡献方向
1. **新增引擎适配器（Engine Adapter）**
   - 在 `crates/okm-protocol/src/model.rs` 中确认或补充 `EngineId` 与能力常量。
   - 在 `crates/okm-core/src/detector.rs` 添加静态指纹探测与单元测试。
   - 编写对应引擎 Hook（Rust crate 或 `native/hook-<engine>` C++20 DLL），链接 `okm-hook-runtime`（`okm_runtime.h`）接入 Named Pipe JSON-RPC 2.0 协议。
   - 在 `session.ready` 中上报支持的 `capabilities`，前端工作台将自动按能力位动态渲染对应面板。
2. **补充 WOLF RPG 特征码**：在 `signatures/wolf/` 新增并验证 JSON AOB 规则。
3. **完善多语言翻译**：补充或优化 `frontend/src/i18n/{zh-CN,en,ja}.ts`。
4. **提交 Bug 反馈**：在软件 **设置与自检** 页面点击 **一键导出诊断包 (.zip)**，附带复现步骤与游戏引擎版本提交 Issue。

## 4. 提交 PR 前检查清单
- [ ] `pnpm --dir frontend run build` 通过
- [ ] `cargo test --workspace` 全部通过
- [ ] `node agents/mvmz/mvmz-agent.test.mjs` 全部通过
- [ ] 确认未提交任何日志文件（`*.log`）、用户存档或闭源运行时二进制
