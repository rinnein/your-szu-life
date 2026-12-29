# 泥深（Your SZU Life）开发说明

## 先读架构索引，再改代码

- 每次任务先查阅 [`architects/INDEX.md`](architects/INDEX.md)，定位入口、路由、前后端模块、依赖和测试；再阅读所有与此次修改有关的专项契约。以当前源码和 manifest 为事实依据，不能仅凭索引猜测实现。
- 专项规范为强制规则，不是可选参考：
  - UI、逻辑导航、Android WebView 与系统栏：[`architects/frontend.md`](architects/frontend.md)。
  - Rust workspace、Tauri IPC、构建、测试与发布：[`architects/backend.md`](architects/backend.md)。
  - 设备组网、同步、校园网、配对授权：[`architects/network.md`](architects/network.md)。
  - MCP、深链、端口、WorkBuddy：[`architects/integration.md`](architects/integration.md)。
- **每次修改项目后、提交 Git 前，必须复核并更新架构索引及受影响的专项规范。** 新增、删除、重命名、迁移功能/路径，调整依赖、路由、跨层合约、构建或验证流程时，必须将索引更新与代码纳入同一提交；纯内部实现不影响索引时，仍须确认索引有效，无需无意义地修改日期。不得把失效链接、错误路径、过时约定留给后续 Agent。

## 全局开发原则

- 优先复用 TanStack、`material/react`、motion 与现有 `src/ui` 组件，不新增第二套 UI 库。使用语义色彩和现有通知桥（`toast`、`Banner`、`AlertDialog`），不得用原生 `alert()` 等替代；设置和向导显式建模异步状态，读取失败不得把默认值写回。
- Rust 优先复用当前 crate 和库，保持 workspace 依赖单向无环。存在成熟数据处理库/框架时先向用户询问是否引入。应用版本唯一来源为 `package.json`；不得用 `allow(dead_code)` / `allow(unused)` 掩盖问题。
- 新增或修改业务功能时，检查前端、Tauri 命令/权限/守卫测试、MCP 工具或资源及参数契约是否同步；不适合对 AI 开放的功能必须在提交说明中明确技术理由。
- 本地服务默认只监听回环，端口由统一分配器管理；EasyTier 的明确例外与安全边界见专项规范。凭据、密码、Cookie、密钥、配对 secret 和个人数据不得泄漏至日志、外部状态契约、协议或索引。
- 桌面端仅构建当前平台；Android 只构建 aarch64 APK，除非用户另有明确指示。考虑 Linux/Windows/Android 的平台条件，先执行受影响范围的验证，不得用无关 lint baseline 或放宽检查掩盖失败。

## 提交与验收清单

- [ ] 检查 Git diff，复核并更新 `architects/INDEX.md` 和受影响的专项契约，确保新路径/入口可定位、无失效链接。
- [ ] 前端变更运行 `vp check`、`vp test`，按需 `vp run build`；Rust 增量运行 `cargo check -p <crate> --manifest-path src-tauri/Cargo.toml` 和 `cargo test -p <crate> --manifest-path src-tauri/Cargo.toml`，全 workspace 验收带 `--workspace`。
- [ ] 按对应专项规范完成额外验收（MCP、导航、Android、WorkBuddy 等），修复能够验证的问题；长耗时测试按 backend.md 规定排查，不随意忽略。
- [ ] 如实区分代码检查、自动化测试、真实设备和真实账户验收；没有实际执行的验证不得声称通过。

<!--VITE PLUS START-->

# Using Vite+, the Unified Toolchain for the Web

This project is using Vite+, a unified toolchain built on top of Vite, Rolldown, Vitest, tsdown, Oxlint, Oxfmt, and Vite Task. Vite+ wraps runtime management, package management, and frontend tooling in a single global CLI called `vp`. Vite+ is distinct from Vite, and it invokes Vite through `vp dev` and `vp build`. Run `vp help` to print a list of commands and `vp <command> --help` for information about a specific command.

Docs are local at `node_modules/vite-plus/docs` or online at https://viteplus.dev/guide/.

## Built-in Commands vs Scripts

`vp <name>` runs a built-in command. `vp run <name>` runs a `package.json` script or a `vite.config.ts` task. Scripts cannot overwrite built-ins, so `vp dev` and `vp run dev` may do different things. Check `package.json` and `vite.config.ts` first, and run `vp run <name>` when the project defines a script or task with that name.

## Running Scripts

Run TypeScript and JavaScript files with `vpx <file>`, for example `vpx ./scripts/seed.ts --dry-run`. It handles enums, decorators, JSX, and tsconfig `paths`, so do not add `tsx` or `ts-node` to run scripts. `vpx --watch <file>` reruns the file when a file it uses changes, in place of `tsx watch`. `vp node <file>` runs plain Node.js.

## Tool Versions

Run `vp toolchain` to show versions and relationships in the active Vite+
release. Add a tool name to select part of the graph. For example, run
`vp toolchain vite`. Use `--global` to ignore the local `vite-plus` package. Use
`vp why <package>` to show the package-manager dependency graph.

## Review Checklist

- [ ] Run `vp install` after pulling remote changes and before getting started.
- [ ] Run `vp check` and `vp test` to format, lint, type check and test changes.
- [ ] Check if there are `vite.config.ts` tasks or `package.json` scripts necessary for validation, run via `vp run <script>`.
- [ ] If setup, runtime, or package-manager behavior looks wrong, run `vp env doctor` and include its output when asking for help.

<!--VITE PLUS END-->
