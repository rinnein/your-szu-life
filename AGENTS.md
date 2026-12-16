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

---

前端实现过程中，尽量使用 TanStack、material（floor/material，Material 3 Web Components）与 motion 等已有的库，最好不要自行通过写CSS和原生HTML来实现UI组件。
后端实现过程中，所有数据处理如果有成熟的处理库与框架的，最好向我询问是否安装这些库来简化实现。

---

前端实现时，任何通知、警告等，应当尽可能使用 `src/ui` 里封装好的 `toast`（用于显示某个操作的返回状态结果）、`Banner`（用于显示持久性的警告信息）、`AlertDialog`（用于显示需要用户确认的警告信息） 等组件，而最好不要通过 setXXXMessage() 等未封装的方法，alert()、console.log() 等原生方法来实现。

### 前端 UI 架构约定（Material 3）

- 组件来源分两类：MD3 已有的组件（`Button`、`Card`、`Dialog`、`Select`、`Switch`、`Checkbox`、`Radio(s)`、`TextField`、`Tabs`、`List`、`Progress`、`LoadingIndicator` 等）由业务代码**直接从 `material/react` 导入**，不要在 `src/ui` 里再包一层、也不要转出口；`src/ui` 只放 material 没有的缺口组件（Banner、DataTable、Disclosure、NumberField、Pagination、Avatar、Kbd、ScrollShadow、Chip、AdaptiveTabs、ActionMenu、SettingRow、toast 命令式桥接）。不要新增第二套 UI 库。
- 视觉令牌来自 MD3：`src/theme/` 用种子色生成 `--mtrl-sys-color-*`，`src/index.css` 的 `@theme inline` 把 `text-muted`、`border-separator`、`bg-surface` 等 Tailwind 工具类映射到这些角色上。写新样式时优先用语义类或 MD3 角色变量，不要再引入字面色值。
- 深色模式由 `data-theme-mode` 与 `color-scheme` 驱动；Android 端种子色由 Kotlin 桥读取壁纸色，桌面端可在设置页手动选色，二者互斥，用户手动选色后壁纸不再覆盖。
- material 的组件强制使用 shadow DOM，组件外观只能通过 CSS 自定义属性影响。需要给宿主加布局时用宿主标签（如 `m-button`）或外层容器，不要试图用选择器穿透 shadow root。
- 缺口组件（DataTable、Banner、Disclosure、Avatar、Kbd、Pagination、ComboBox、CheckboxGroup、ScrollShadow、NumberField、Toast 命令式 API、ProgressCircle、SettingRow）在 `src/ui` 内自建，保留原有复合 API 形状以降低迁移成本；不要为了这些去引入第二套组件库。
- 对话框统一在标题栏左上角提供叉号关闭：`closeButton` 由 `src/theme/material-defaults.ts` 全局打开（测试 setup 同步应用），位置由 `src/index.css` 的 `m-dialog::part(header-close)` 覆盖成左侧；业务代码**不要**再在 `actions` / `slot="actions"` 里放仅用于关闭的「关闭」按钮。确实不可关闭的阻塞/进度对话框在宿主上加 `dialog-no-close` 类（material 的布尔属性无法显式关闭全局默认），并用 footer 的主操作收尾。
- 设置页与初始化向导共用一套版式语法：`.settings-panel` / `.onboarding-wizard` 负责 24px 区块节奏与 `tabular-nums`，tab 与步骤组件**不要**再给自己套 `max-w-*` / `space-y-*` / `grid gap-*` 外层；material 卡片正文自带 16px 内边距，页面不要再叠 `p-4`/`p-6`。「标题 + 说明 + 控件」行一律用 `src/ui` 的 `SettingRow`/`SettingList`（行本身不带 ARIA 分组，控件的 `aria-label` 由调用方给），卡片内需要再分节时用 `.card-group` + `.card-group-title` 而不是嵌套第二张 `m-card`，进行中的提示用 `.status-line`。12px 圆角卡片内的块用 `rounded-inner`。
- 设置与向导里的状态一律显式建模：读取类数据用 `src/async-state.ts` 的 `Async<T>`（`idle | loading | ready | error`）+ `useAsyncLoad`，渲染处穷尽分支——**读取失败时禁止用默认值兜底后再写回后端**；操作进行中用 `src/use-pending.ts` 的 `usePending` 按键登记（`isPending("save")`），不要再加独立 `busy` 布尔位，同键重复触发会被直接忽略，因此键盘回车与按钮点击共用同一入口是安全的。不要在 `setState` 的 updater 里发起请求；乐观更新失败必须回滚到上一次确认落盘的值。面板级状态用可辨识联合（如 `{status:"idle"|"syncing"|"done"|"failed"}`），不要用多个并发布尔位拼状态。
- 页面顶栏是 `src/shell/TopAppBar.tsx` 里对 material `m-top-app-bar` 的组合：返回键、标题、搜索与页面动作都以 light DOM 放进 `leading`/`trailing`/标题槽位，因此它们仍能带 `data-webview-navigation`（material 自己的 IconButton 把真实按钮放进 shadow root，做不到）。顶栏壳子默认 `position: absolute`、固定 64px，已在 `src/index.css` 里用 `::part(top-app-bar)` 覆盖成静态定位；外层 `.top-app-bar` 用 `position: sticky` 吸顶、并用 `margin-inline: calc(50% - 50cqw)` 横向撑满内容区（`cqw` 基准是 `.app-content` 的 `container-type: inline-size`，代价是内容区内的 `position: fixed` 元素改为相对内容区定位——浮动层请用 `createPortal(..., document.body)`）。该撑满依赖「顶栏祖先链水平居中且无横向内边距」，新增页面不要把顶栏放进别的容器里。**顶栏块（顶栏 + 说明文字）必须是页面内容容器的直接子元素**：`TopAppBar` 返回的是顶栏与其说明文字两个同级节点，页面若把它们放进带 `gap` 的 grid/flex 容器，容器的 gap 会插到两者之间（实测 `gap-6` 的上课时间表被顶成 32px，首页/学习/生活 `gap-12` 折算 56px）。吸顶不受这个嵌套影响：实测 sticky 在 gap 容器里同样贴得住顶边，别为了吸顶去动结构。间距只有两处定义：顶栏↔说明文字 8px（`.top-app-bar-description`），顶栏块↔正文第一个内容块 24px（`.page-surface-inner :is(.top-app-bar, .top-app-bar-description) + *:not(.top-app-bar-description)`，唯一那条 `:not` 是为了不把说明文字自己算成正文第一块），页面自己不要写这两个间距；内容块自己的节奏写在该内容块的 `margin` 上。滚动状态交给 material 自己按 `window.scrollY` 驱动，不要传 `no-scroll` 或调 `setScrollState`。顶级部件页（首页/学习/生活/设置）用 `showBack={false}`，只有子页面给返回键。
- 动效统一走 `src/motion/`（motion 库）与 MD3 的弹簧参数；material 自带动效的组件不要叠加二次动画。转场由 `src/shell/AppChrome.tsx` 挂载 `src/motion/PageTransition.tsx`，按 `logical-navigation` 记录的导航动作与路径第一段（`activeDestination`）分三种：`push`/首次挂载与 `back` 是页面层级变化，用 CSS 动画 + 一次强制回流重播；顶级部件之间切换（底栏/rail，`replace` 且换了部件）用 motion 播放 M3 fade-through（判定在 `src/motion/page-transition-kind.ts`）；同一逻辑页面内的 tab、筛选器切换（`replace` 且部件不变）不动画。**不要**改成给包裹元素换 `key` —— 换 key 会在同一批次里卸载整棵路由子树，打断正在进行的 history 回退（表现为点返回后停在原页）。入场方向取自 `logical-navigation` 记录的导航动作，因此 `record(...)` 必须在导航开始之前完成（它只写 ref、不触发渲染）。
- 窄屏底栏的选中药丸由 `.app-nav-bar` 壳里的 `.app-nav-indicator`（motion）跨项滑动绘制：material 的 `m-navigation-bar` 退成透明的 `.app-nav-bar-inner`，并把 `--mtrl-sys-color-secondary-container` 覆盖为 `transparent` 以隐藏它自带的「每项独立淡入」药丸。药丸底色定义在壳上的 `--app-nav-indicator-bg`，**不要**让它去读 `secondary-container`，否则会被 inner 的覆盖一起抹掉。药丸位置从 material shadow root 的 CSS parts（`[part~="indicator"]`）量取，`useNavigationIndicatorBox` 在选中项、尺寸与字体变化时重测；宽屏 rail 保留 material 内置指示器。
- Android 的原生浏览器栏（`NativeWebViewChrome` 自绘的 `MaterialToolbar`）**只在外部页面出现**：统一认证、自助服务、官方网费等受控打开的非 Tauri 本地页面才需要它提供标题与返回/刷新；本地页面一律由 Web 顶栏负责，因此 Android 本地页面不会收到 `native-toolbar-ready`，也就不会再隐藏页内的 `data-webview-navigation` 控件。判定依据是当前 document 的来源是否属于本地 origin（`ApplicationBackPolicy.localDocument` → `shouldShowBrowserToolbar`），切换页面时随 `document` 通知即时显隐。
- Android 的状态栏与「小白条」（手势导航条）共用同一套沉浸式逻辑：上下两条 inset 区域各由一块占位视图（`NativeWebViewChrome` 的 `statusBarBand` / `navigationBarBand`）绘制，因为 Android 15 起 `window.statusBarColor` / `navigationBarColor` 会被系统忽略、边到边模式下只能自己画；旧版本系统会用不透明系统栏盖住这两块，效果一致。`SystemBars.apply(window, statusBar, navigationBar)` 一个入口给两条栏上色并一起决定图标明暗，内容区留白由 `NativeWebViewChrome` 的 insets 监听统一处理（内容不画到系统栏下面，栏上的颜色就是应用自己画的那条带状区域；Android 15 起 `statusBarColor` 被系统忽略时由该区域兜住）。取色规则：**状态栏取「顶部条」当前的颜色**——本地页面是 Web 顶栏（滚动到一定位置会从 `surface` 变成 `surface-container`，因此随滚动变化），外部页面是原生浏览器栏（取其主题色）；**小白条固定取底部导航栏的颜色**，不随滚动变化。Web 端在 `src/shell/native-chrome.ts` 里**读控件的 computed style**得到颜色（不在前端重复 M3 令牌值），用 `chrome-status-bar:#rrggbb` / `chrome-nav-bar:#rrggbb` 两条消息推送，并且只在颜色真的变了时才发——滚动每一帧都发会刷爆原生侧。原生侧解析失败或还没收到推送时退回主题的 `colorSurface` / `colorSurfaceContainer`。
- 日志插件的 `Webview` 目标是「每条 Rust 日志过一次 JNI 转发」，因此**不要**给它或 `Stdout` 放开 DEBUG/TRACE：`jni` crate 会为转发本身的 JNI 调用再记一条日志，两者互相放大，真机实测几秒内刷出每秒上万行并把主线程压到 ANR。现状是 `src-tauri/crates/szu-core/src/logging.rs` 的 `quiet_targets` 只放行 Info 及以上、并在 `app.rs` 里关掉 `jni`/`tao`/`wry` 等噪声库；逐条的 DEBUG/TRACE 应用日志仍然写进日志文件（由用户的保留级别控制）。
- 测试里 material 控件的角色与可访问名称在 shadow root 内部：全局补丁 `src/test-setup-element-internals.ts` 让 `getByRole` 能穿透 open shadow root；输入请用 `src/ui/testing.ts` 的 `typeInto`，断言可见文案请用 `hostOf` 取宿主元素。

---

使用cargo/tauri指令进行任何测试或构建时，除非手动明确之处执行，否则必须遵循以下关于架构选择的注意事项：

- 桌面端构建仅对当前平台进行构建
- Android构建仅对 aarch64 架构进行apk构建，不要构建universe包
- 进行测试时，需要考虑对 桌面端(Linux/Windows)/Android 的平台指定代码，保证CI中需要构建的平台能够全部通过cargo test的基本构建
- 不要 allow(dead_code) 或 allow(unused) 来绕过检查，需要明确确定是真的没用(直接删掉)或是特定平台测试专用(配置好cfg)

## Rust workspace 结构

`src-tauri` 是 workspace 根，同时仍是 app 包自己的目录：`Cargo.lock` 在
`src-tauri/Cargo.lock`、`target/` 在 `src-tauri/target`，因此 Android 的
`gen/android/buildSrc`（按 `rootDirRel` 找 `libyour_szu_life_lib.so`）、Gradle 读取的
`../../Cargo.lock`、CI 缓存与打包路径都不需要改。成员 crate 在 `src-tauri/crates/`，
完整地图与约定见 `src-tauri/crates/README.md`。

依赖方向只能从下到上：`szu-build-support` → `szu-core` →（`szu-download` →
`szu-runtime`）与 `szu-app-content` / `szu-enrollment` / `szu-jxxk` / `szu-lms` /
`szu-oj` / `szu-uooc` → `szu-todos` / `szu-mesh` → app。新增功能先放进已有 crate；
要开新 crate 时也必须落在这个方向上，不要制造循环依赖。

- 测试与检查用 `--workspace`：`cargo test --workspace --manifest-path src-tauri/Cargo.toml`。
  不带 `--workspace` 只跑 app 包自己的测试，功能模块的测试在各自 crate 里。
- 日常增量验证只需 `cargo check -p <crate>` / `cargo test -p <crate>`。
- `szu-*` 的 `pub` 只为跨 crate 编译服务，不是对外公共 API；不要在 crate 之外新增
  对内部类型的直接依赖。
- 用到 `cfg(desktop)` / `cfg(mobile)` / `cfg(dev)` 的 crate 必须有自己的 `build.rs`
  调用 `szu_build_support::emit_platform_cfgs()`——`tauri-build` 只给它自己那个 crate
  打印这些 cfg。`.env` 的编译期注入同理走 `emit_embedded_env()`。
- 数据库迁移跟随模块（`<crate>/src/<module>/migrations.rs`），通用 SQLite 句柄工厂在
  `szu_core::migrations::db`。
- 应用版本唯一来源是仓库根的 `package.json`（`tauri.conf.json` 的 `version` 指向它，
  因此运行时 `package_info().version`、Android 的 `versionName/versionCode`、发布资产名
  都跟着它走）。Cargo 的 `[workspace.package].version` 必须与它一致，app 的 `build.rs`
  会在构建期直接报错；运行时不要再读 `CARGO_PKG_VERSION`，需要版本时用
  `package_info().version`。
- 命令注册：`#[tauri::command]` 跟随模块留在各自 crate，`src/build.rs` 的
  `AppManifest` 命令表、`permissions/default.toml` 与各 `commands.rs` 仍由
  `src/tests.rs` 的命令名守卫测试交叉校验。
- `build.yml` 的 `on.push.paths` 是 canary 构建触发的 allowlist，只列真正进入产物的
  输入。根目录新增通过 `include_str!` / `emit_embedded_env()` 编进二进制的静态资产
  （如 `campus-network.json`、`easytier-peers.json`、`periods.json`）时，必须同步把该
  文件加进这份列表，否则改了资产却不会触发重新打包。tag push 不评估路径过滤器，
  正式版不受影响。

---

写测试/执行测试时，如果发现有耗时极长的情况：

1. 先检查测试逻辑是否正确，是否有死循环或无限等待的情况，如果是测试逻辑问题，先修复测试逻辑再执行测试。
2. 如果测试逻辑没有问题，检查是否是因为测试中使用了网络请求或其他外部依赖导致的耗时过长，如果是这种情况，考虑使用mock或stub来替代真实的网络请求或外部依赖。
3. 如果测试逻辑和外部依赖都没有问题，检查是否是因为测试数据量过大导致的耗时过长，如果是这种情况，考虑使用更小的数据集或优化测试数据的生成方式。
4. 如果以上都没有问题，考虑使用异步测试或并行测试来提高测试效率，或者将耗时的测试拆分成多个小的测试用例。
5. 如果还是有超时，但测试本身具有不可代替的必要性，则默认允许在测试中使用 `#[ignore]` 来跳过该测试，但必须在测试函数上添加明确的注释说明为什么需要忽略该测试，以及在什么情况下可以取消忽略。

---

## 功能模块 MCP 服务规范与检查清单

本项目为所有核心业务能力提供本地公开的 Model Context Protocol (MCP) 服务，支持外部大模型客户端（如 Cursor、Claude Desktop 等）及内部 `rig-core` 智能体调用。

在开发、重构或新增任何业务功能模块时，必须遵守以下规范：

### 1. 强制同步检查规则

- **新增业务功能时**：除了提供前端 UI、路由与 Tauri commands 之外，**必须同步检查并提供对应的 MCP 工具（Tool）或资源（Resource）实现**。若该功能不需要对 AI 开放，必须在代码提交说明中显式给出技术理由。
- **修改现有功能接口时**：若变更了数据结构或业务逻辑，必须同步更新该功能模块下 `mcp.rs` 中的工具实现、参数 Schema 与文档描述。

### 2. 实现与技术选型约定

- **协议框架**：统一使用 `rmcp` 宏体系（`#[rmcp::tool]` 与 `#[rmcp::tool_router]`），参数统一封装于 `rmcp::handler::server::wrapper::Parameters<T>`。
- **端口与安全限制**：所有需要监听本机回环端口的本地服务统一由 `src-tauri/crates/szu-core/src/ports` 分配，端口段互不重叠：MCP `53901..=54000`、aria2 RPC `54001..=54100`、JXXK 录像下载入口 `54101..=54200`、设备自组网 `54201..=54300`。MCP 优先使用设置中持久化的端口（`mcp.port`），被占用时切换到段内其它端口、永久保存新端口并通过 `app://port-notice` 弹模态框告知；任一端口段耗尽时记录 `log::error!` 并同样弹模态框。所有服务**仅监听本地回环地址 `127.0.0.1` / `localhost`**，绝对禁止对外网或局域网广播。显式例外是所有 EasyTier 实例（公共中继与功能实例）都开放两组协议监听端口（同一端口号只承载不同底层传输：tcp+udp 一组、ws+quic 一组，绑 `0.0.0.0` 才能被对端直连/打洞，端口由 `ports` 的 Mesh 段互异分配）；功能实例另外经进程内 `ring://` 连本机公共中继做预热，并直连 `easytier-peers.json` 的 rendezvous（账号网络只跨一层 foreign，见下）。安全性由网络密钥与 secure-mode 承担。
- **协议 URI Scheme 规范**：所有通过协议暴露的端点统一注册为 `your-szu-life://`，并严格区分两大 route 空间：
  - `your-szu-life://page/...`：用于控制客户端打开/激活特定前端页面（如 `page/study/uooc`、`page/life/campus-payments/electricity` 等）。`page/pair-login?secret=<64hex>` 是远程授权登录的一次性邀请，由新设备的二维码或设置页产生；它**不加入** MCP `open_page` 列表，secret 也不得写进路由、WebView URL 或日志。
  - `your-szu-life://data/...`：用于传递与订阅结构化数据/MCP Resources 资源（如 `data/auth/profile`, `data/electricity/status` 等）。
- **类型契约**：所有工具入参和出参必须 `derive(Serialize, Deserialize, schemars::JsonSchema)`，并提供清晰详尽的中文描述字段，杜绝任何未定义结构或无提示的 JSON Value。
- **子路由导出**：工具胶水统一放在 app crate 的 `src/mcp/features/<功能>.rs`（导出命名的 `pub(crate) fn xxx_tools(...) -> ToolRouter`），并在 `src/mcp/server.rs` 中合并接入全局路由器。`rmcp` 的 `ToolRouter<H>` 由处理者类型决定，所有工具必须与 `UnifiedSzuMcpService` 处在同一个 crate，因此**不要**把 `mcp.rs` 分散回各功能 crate。
- **内部智能体互通**：所有 MCP 工具必须兼容 `rig-rmcp`，确保应用内置的 `rig-core` 智能体能够通过 `tools_from_server` 直接动态挂载并使用。

### 3. 开发验收检查清单 (Checklist)

每次提交功能前，逐项检查：

- [ ] 对应模块下已创建或更新 `mcp.rs` 并完成工具注册。
- [ ] 工具名称符合命名规范（`<module>_<action>`，如 `uooc_search_qa_bank`）。
- [ ] 工具入参均已实现 `schemars::JsonSchema`，且字段具有明确的注释描述。
- [ ] 若涉及页面跳转或数据快照，已分别在 `your-szu-life://page/...` 与 `your-szu-life://data/...` 下补充对应 URI 契约。
- [ ] 运行 `cargo test --workspace --manifest-path src-tauri/Cargo.toml` 验证 MCP 单元测试与 Schema 生成。
- [ ] 本地 MCP 服务（HTTP/SSE 与 stdio）能够正常返回该工具的调用结果。

---

## 设备自组网、设置同步与校园网访问

- **组网实现**：`src-tauri/crates/szu-mesh/src/mesh` 把 `easytier`（git 依赖，固定 rev）链进进程，始终 `no_tun`，不创建 TUN 设备、不使用 Android VpnService、不改系统路由/代理。进程内有两种实例（`node::MeshRole`）：
  - **常驻公共中继**（`mesh/public_node.rs`）：网络名固定 `your-szu-life:public:init`、密钥由固定种子散列得到，应用启动即拉起、不随同步/校园网开关停止。它开放两个协议监听端口组（同一端口号只承载不同底层传输：tcp+udp、ws+quic 各一组，经 `ports::reserve_loopback_n` 一次互异分配；wg 面向 TUN、wss 需 TLS 证书、faketcp 依赖 WinPcap/Npcap 的 `packet.dll`，均未启用），子网为 `10.127.0.0/16`（避开 EasyTier 默认的 `10.126.126.0/24` 引导子网），`relay_network_whitelist = "your-szu-life:*"`（默认值 `"*"` 会给任意网络做中继，必须显式收紧）。它在启动时把根目录 `easytier-peers.json` 的发现协议展开成实际端点并**预热缓存**（`node::resolved_relay_peers`），供功能实例直连复用，避免临时实例冷解析。
  - **功能实例**（主自组网、配对 host/client、签到房间）：与公共中继使用同一套协议监听（tcp+udp / ws+quic，绑 `0.0.0.0`；功能实例因此也能被对端直连、在有数据流量时由 `lazy_p2p` 升级为 P2P，而不是永远只能经中继）。peer 有两类：本机公共中继的 `ring://<instance-id>`（预热/本地中继）+ 已预热好的 rendezvous 端点（`ring` 之外**直连**）。账号网络相对 rendezvous 只跨**一层** foreign，跨设备 peer 发现才成立。**反例（曾经的回归）**：若功能实例只经公共中继中转，账号网络就成了 foreign-of-foreign（public:init 又被社区中继当作 foreign 网络转发），EasyTier 不会把某个 foreign 网络的 peer 发现经「并非该网络成员」的节点继续转发，于是出现「public:init 互联正常、子实例却互相看不见」。两种角色都统一 `relay_network_whitelist = "your-szu-life:*"`，只为本项目网络转发、绝不放开 `"*"`。
  - 两种实例共用一个进程级 `NativeInstanceManager`：`ring://` 注册表挂在 manager 内部的 `CoreProcessRuntime` 上，每个 Node 各建一个 manager 会连不通。功能实例依赖本机公共中继做 ring 预热，它起不来时直接报错，不回落预置 peer。
  - EasyTier secure-mode 常开（配置只写 `[secure_mode] enabled = true`：x25519 密钥对由 EasyTier 解析 TOML 时随机生成、不持久化，节点重启即换新，公钥经 route peer info 动态广播；不支持的对端优雅回退为不加密会话）。它是**按 peer 对的端到端**加密，中继只转发密文，看不到同步/门户明文。
  - 对等设备之间的 TCP 走 `ffi-dataplane`（`data_plane_tcp_bind/connect`），两端再经 `bridge.rs` 桥到本机回环，因此 HTTP 服务与 `reqwest` 只认 `127.0.0.1`。跨版本未做验收：只有双方派生出的网络名/密钥一致、且 EasyTier 协议版本兼容时才能互通。
- **身份**：`mesh/identity.rs` 由 vault `fixed.account.profile` 派生 `network_name = your-szu-life:self:<sha256(学号)前16位>` 与 `network_secret = Argon2id(密码, salt=学号+校园卡号)`。改统一认证密码等于换网络，其它设备需先用新密码登录才能重新入网。同一文件另有与账号无关的 `public_identity()`（固定网络名 + 固定种子散列密钥），只服务常驻公共中继。
- **同步白名单**：只有 `settings_sync/items.rs::ITEM_DEFS` 里的项会同步（UOOC 登录态/AI/运行设置/题库、OJ 账号密码、宿舍区与教工区「单独配置」凭据、宿舍信息）。`fixed.account.profile`、authserver 会话、lms/jxxk 会话与 `settings.sqlite` 本地偏好永不同步。合并由 Loro CRDT 负责：单值项整项 LWW，OJ 按站点、题库按行独立合并；同一 key 的并发写入由 Loro 决定胜者，不再冻结。同步检查点位于 `mesh/sync/<account_fingerprint>.loro.enc`，使用设备主密钥加密并按账号隔离；`uooc.session` 只记录显式登录/全局退出，cookie 刷新不写入。
- **校园网访问**：`netproxy/reachability.rs::campus_reachable()` 是「本机此刻能否直接到达校园网」的唯一信号——区域判定为校内即真，否则用 `campus-network.json` 的 `alwaysDirect` 门户地址做一次 TCP 探测（60 秒缓存，只用系统 DNS，绝不问校内 DNS）。`rewrite_origin` / `origin_override_target` / `CampusResolver` / `campus_access` 全部按它决策：可达时走校内优化（`onCampus` 改写 + 校内 DNS 优先 + 白名单直连/开关）；不可达时关闭校内优化，`overrides.fallback`（如 jxxk → `c46.szu.edu.cn`）就是学校公开公网出口，校内域名也不再先问校内 DNS。`netproxy/campus_access.rs` 负责校外兜底：校内目标先走公网出口，对「校外生效目标」（命中 override 时取 fallback）做 `host:port` 探测（60 秒缓存），确认公网出口也不可达才改走 overlay 代理；非校内目标永远不经过 overlay。借用同账号设备的出口**不经过任何开关**；在校设备上的 `mesh/campus_proxy.rs` 只接受 `is_campus_target` 白名单内的目标，并且只在本机「同账户校园网共享」开关打开时响应（默认开启，范围就是 `campus-network.json` 的 CIDR / IPv6 前缀 / 校内域名）。**注意语义**：因为始终 `no_tun`，EasyTier 本身**不承担**子网代理（`proxy_networks`）或出口节点（`exit_node`）——不要给组网配置加这两项；同账户校园网「共享/借用」是**应用层 HTTP 代理**：出口设备在虚拟网 `54302`（`CAMPUS_PROXY_PORT`）上服务，借用端经 `bridge.rs` 把该端口桥到本机回环再交给 `netproxy`。EasyTier 在这条链路里只负责让同账号设备的虚拟网互通，转发严格限定在 `relay_network_whitelist = "your-szu-life:*"` 内。
- **远程授权登录**：未登录设备在初始化向导 `auth` 步骤经 `szu-mesh::mesh::pair_login` 启动一个临时 EasyTier 实例（与其它功能实例一样开放协议监听；网络名 `your-szu-life:login/pair:<hash>`，密钥与 6 位码由二维码里的随机 secret 派生；实例经 `ring://` 连本机常驻公共中继做预热，并直连 rendezvous，账号网络只跨一层 foreign 才便于跨设备互相发现）。已登录设备通过深链或设置页扫码/粘贴加入同一网络，确认后把 vault 里的校园卡号 + 密码用 AEAD 加密后一次性 POST 给新设备；新设备继续走原 `begin_setup_authentication`。配对网络不进入正式设备列表/同步/校园网出口，也不对 MCP 开放（凭据外泄口）。
- **P2P 只按需打洞**：`build_config_named` 给两种角色都写 `lazy_p2p = true`。消极打洞会在这里变成持续噪声：公共中继处在「所有安装共用一个公共网络」的全局网络里、功能实例除 ring 本机中继外还直连 rendezvous，空闲时也会每 5 秒对网络里每个已知 peer 发起打洞，而 TCP 打洞失败在上游不会退避（`hole_punch::tcp` 的 blacklist 只在 `InvalidServiceKey` 时写入），于是对端掉线/手机被挂起/家庭路由不做 hairpin 时同一条 `hole punching task failed` 会一直刷到路由过期。`lazy_p2p` 保留「有数据流量（30 秒窗口）时才打洞并升级为直连」的语义（功能实例现在也有协议监听，所以有数据时能升级为直连 P2P），别改成 `disable_p2p`（会丢掉同局域网两台设备的直连）也别删。
- **日志**：EasyTier 只用 `tracing` 记录日志；仓库显式打开 `tracing` 的 `log` feature，未安装 tracing subscriber 时事件会转发给 `log`，因此与其它日志共用调试页的保留级别与 target 过滤。日志默认保留级别为 `WARN`。`szu_core::logging` 在默认保留级别下会丢弃 `easytier_core::peers::peer_center::instance` 的 ERROR（peer center 每 5–10 秒向网络里 peer id 最小的成员同步，对端不可达时上游不退避，会在路由过期前刷满同一条 `Timeout`）；把级别降到 INFO/DEBUG/TRACE 时恢复完整记录。
- **构建**：`no_tun` 组网依赖 `dhcp-ipv4`、`icmp-proxy` 与 `endpoint-discovery` 等 feature（前两个缺失会在创建实例时报 `this build does not include ...`，`mesh::node` 有对应的能力校验测试；`endpoint-discovery` 提供 TXT/SRV 与 HTTP(S) 节点发现，默认 STUN 的 `txt:stun*.easytier.cn` 依赖它）；`easytier-proto` 需要 `protoc`。

---

## 逻辑页面与返回行为

本项目的“返回”语义以**应用级逻辑导航栈**为准，不以 WebView 的 `window.history` 为准。实现或修改页面导航时遵循以下约定：

### 页面层级

- 首页（`/`）是逻辑导航栈的 root。
- 顶级部件只有四个，宽屏 rail 与窄屏 bar 显示完全相同的入口：首页 `/`、学习 `/study`、生活 `/life`、设置 `/settings`。
- 子页面在路径上带归属前缀：`/study/uooc`、`/study/oj`、`/study/computing`、`/study/class-timetable`、`/study/academic`、`/study/enrollment/...`、`/life/campus-network`、`/life/campus-payments/...`。返回层级由路径层级决定（例如从 `/study/uooc` 返回落到 `/study`）。
- 「关于」与「诊断日志」不是独立路由，而是设置页的 tab：`/settings?tab=about`、`/settings?tab=debug`（后者仅在调试模式启用后出现）。
- WebVPN 没有独立页面与入口：需要校外访问的操作在发起前探测，只在确实需要 2FA 时弹出确认 Dialog。
- 功能模块内部通过 tab、筛选器或步骤切换内容，仍属于同一个逻辑页面；这些切换不应制造新的返回层级。
- 功能模块内部再次打开的独立页面或外部门户（例如官方网费页面）才建立新的子逻辑页面或独立窗口。
- OJ 只保留两级：`/study/oj` 是系统选择页，每个 OJ 系统内只有一个逻辑子页；班级选择、测验列表与答题页都是该子页里的 `replace` 状态，系统只有一个班级时自动进入该班级。答题页的返回先收回该班级的测验列表（顶栏返回与 Android 系统返回共用 `src/page-back.ts` 的页内返回处理器），再按一次才离开系统。

### 导航实现规则

- 统一通过逻辑导航 API（如 `LogicalNavigationProvider` / `useLogicalNavigation()`）执行 `push`、`replace`、`back` 和 `canBack`，不要在业务组件中直接依赖 `window.history.back()`。
- 页面内部 tab 或同一功能页的 URL/状态切换使用 `replace`；需要形成新的页面层级时才使用 `push`。
- TanStack Router 的 WebView URL 同步应使用替换语义（`replaceState` 或 memory history），避免把逻辑页面切换写入真实 WebView history。
- 深链接进入功能页时，应补齐逻辑栈上下文（由路径层级推出：`[/, /study, /study/enrollment, 当前页面]`），使返回仍能回到上一层级。
- 单 WebView 内打开网费 fallback 页面时使用 `location.replace()`；不要通过 `location.href` 或普通链接额外堆积 WebView history。
- 需要独立生命周期、取消任务或对应 Android Activity 的外部/门户页面，使用独立 `WebviewWindow` / `FeatureActivity`；关闭后应回到其父逻辑页面并清理关联任务。

### 返回入口

- 桌面窗口关闭、Android 系统返回键、应用内页面返回按钮必须调用同一套逻辑返回桥接，保持行为一致。
- 返回按钮应绑定 HeroUI 等现有组件的标准事件（例如 `onPress`），并确认事件链路最终到达原生关闭/返回实现；不要只验证函数被调用。
- 当逻辑栈没有可返回页面时，才执行 root 页面或当前原生窗口的默认退出行为。
- Android 上，系统返回键、原生栏返回与页面返回按钮（经 `back-request`）在有模态框打开时都只关闭最上层模态框（`m-dialog`、模态 `m-drawer`、`m-bottom-sheet`、`m-side-sheet`），不触发逻辑栈返回；非模态浮层（如 OJ 的 docked `Drawer`）不算。识别与关闭逻辑在 `src/android-back.ts` 的 `activeOverlay()` / `dismissOverlay()`，新增模态控件时同步扩展选择器。
- 不要把“调用了 `back()`”等同于“Activity 已关闭”；Android 必须验证桥接、Activity/窗口状态和前台页面。

### 修改与验收清单

1. 先判断变更是同一逻辑页面内的状态替换，还是新的逻辑页面；据此选择 `replace` 或 `push`。
2. 检查桌面、Android 和页面按钮是否都复用统一返回桥接。
3. 为逻辑栈、深链接、tab 替换、独立门户窗口和返回边界补充测试。
4. 至少运行 `vp check`、`vp test`、`vp run build`、`cargo test --workspace --manifest-path src-tauri/Cargo.toml` 以及相关 Android 编译检查。
5. 真机 Android 返回键、页面内返回按钮和真实账户门户流程属于独立的手工验收；未安装并点击最终 APK 前，不得声称原生返回已验证。
6. 若 Android lint 报 `EnsureInitializerMetadata`，检查生成的 `SplitInitializer` 与 `AndroidManifest.xml` 的 `<meta-data>` 配对，不要用无关的 lint baseline 掩盖问题。

当前参考实现已经验证了应用级逻辑导航栈、memory history、tab `replace`、深链接 root 补齐、独立网费窗口及统一返回桥接；但此前记录中 Android 真机返回键和真实网费账户流程仍需单独验收，后续工作应明确区分自动化检查、原生设备验收和真实账户验收。

---

## WorkBuddy 专家接入

专家包源码在 `workbuddy/plugins/your-szu-life/`，构建产物在 `workbuddy/dist/`（已 gitignore）。常用命令：

- `vp run workbuddy:test`
- `vp run workbuddy:build`

不可破坏的契约：

- `app_data_dir/integration.json` 是外部程序唯一的状态契约。只写版本/平台、MCP 开关与端口、初始化步骤状态、认证/UOOC 布尔值与枚举标签；**不得写姓名、学号、校园卡号、Cookie、密码或密钥**。Unix 权限 0600，原子替换。新增字段时同步 `src-tauri/src/integration.rs`、MCP 工具 `integration_get_status`、资源 `your-szu-life://data/app/integration` 与 `workbuddy/.../bin/lib/status.mjs`。
- `--silent` 只对本次启动生效（隐藏窗口、第二实例不抢焦点），不写 `startup.silent` 偏好；开机自启仍只写 `--autostart`。不要把它并进 `AUTOSTART_ARG`。
- 桌面端启动时会调用 deep-link `register_all()`；Linux 桌面模板带 `%u` 与 `MimeType=x-scheme-handler/your-szu-life;`，Windows 安装器写 HKCU URL protocol 兜底。这些是外部专家能打开设置/首页/UOOC 的基础，不要移除。
- Linux 安装必须按发行版分流：Debian 系只输出 deb 安装 bash 命令、Arch 系只输出 AUR（`your-szu-life-bin`）命令，二者由用户执行，agent 不执行 sudo/AUR；其它发行版才由 agent 把 AppImage 安装到 XDG 用户目录。
- 新增/修改 MCP 工具或资源时，同步更新 `workbuddy/plugins/your-szu-life/skills/your-szu-life/references/tool-workflows.md`；若影响状态机或桥管理工具，同步 `bin/lib/bridge.mjs` 与 `bin/lib/status.mjs`。
- 专家包内不得硬编码 token；`vp run workbuddy:build` 会校验 manifest/双语字段/头像/章节结构/密钥形态。WorkBuddy 市场发布是手工动作，本仓库不自动发布。
- 自动化测试覆盖不到 WorkBuddy 客户端导入、Windows MSI/UAC、Linux 真实发行版安装与 UOOC 官方登录；这些属于手工验收，未实际执行前不得声称已验证。
