# 前端 UI、逻辑导航与平台界面契约

默认目录为方案内课程。本班推荐课程在方案内列表中标记。本班推荐、方案内课程、体育课在首次刷新时全量缓存，关键词和大厅筛选在本地完成；其余目录按学校分页访问。必修以学校课程性质为准，缺失时按课程号查培养方案。推荐标识按当前范围已读取的 TJKC 教学班匹配。屏蔽组折叠并排末位，仍能展开和解除。未屏蔽组依次考虑必修优先、用户置顶、AI 排序、学校原序。同一组内保留置顶优先级。AI 排序默认关闭、AI 提示默认开启，可独立切换。排序及教师建议仅使用当前工作区内教学班 ID、课程号和教师仍匹配的记录；课程组评价按学校课程号呈现，不借给异号同名课程。课程组评价和教学班的 AI 注释、评价共用 AI 提示开关，各自在对应范围的 Material 卡片中显示，与学校返回的教师、时间、地点和备注分开。评价保持纯文本，来源只在用户点击后打开。授课地点旁的跨校区提示依据学校档案的默认校区与实际授课校区，不受 AI 提示开关或目录校区切换影响。

`/study/enrollment` 默认进入选课大厅。预选阶段展示我的志愿和草稿课表，直选阶段提供一次性选课、换班和独立抢课助手。培养方案与冲突在当前页面弹窗内查看，课程号优先匹配，异号同名只提示可能相关。已选课程的换班入口把课程类别和关键词传给大厅；类别未知或查询尚未匹配当前目录与关键词时隐藏旧教学班及其操作，类别未知时提示用户先选目录。只读历史批次不允许放弃志愿草稿。`use-live-enrollment.ts` 在可见的在线选课页续租。准入初始化期间低频探测学校，未登录时只低频检查同账号设备的会话，只读缓存页不续租。刷新状态来自共享快照。进入在线选课页先检查本机和同账号设备的会话；确实需要发起登录时，先确认可能让其他已登录端下线，再进入验证码流程。等待时显示可重试的页内提示，准入核验中使用信息提示，不显示为准入被拒绝。Channel 确认个人准入后，登录页立即回到原页面，不等待尚未返回的检查，也不采纳迟到的旧结果。只读缓存页不发起联网会话检查。
选课课表与大厅试排共用 `Schedule` 和日常课表的作息、配色与网格。选课按实际节次与周次判断冲突，同课备选班不互报本地冲突。试排只读当前快照，直选换班预览移除原班，切换教学班保留周次与星期。大厅筛选仅作用于当前页，隐藏冲突或已满时保留已选和草稿班。

选课导航通过 `AdaptiveTabs` 注入页面抽屉，宽屏左栏吸顶。已选课实心显示，预选志愿、未完成抢课任务（含暂停）与试排使用透明虚线。选课、日常周视图与学期课表使用连续分钟轴，优先采用实际起止时刻，早晚自动扩展，半开区间重叠时分栏。只有节次时按作息映射，无法匹配的节次在对应星期列的时刻待定行显示。

选课 OCR 不确定时保留当前图片和点位转手动，可撤销上一点。OJ 识别失败保留当前图片和输入，获取、识别和提交互斥，切换站点隔离旧结果。两处验证码提交失败后均由用户点击「换一张」获取新图。

> 本文件是 AGENTS.md 的强制专项规范。阅读 [INDEX.md](INDEX.md) 定位相关源码；修改相应实现时同步维护本文。

前端实现过程中，尽量使用 TanStack、material（floor/material，Material 3 Web Components）与 motion 等已有的库，最好不要自行通过写CSS和原生HTML来实现UI组件。

前端实现时，任何通知、警告等，应当尽可能使用 `src/ui` 里封装好的 `toast`（用于显示某个操作的返回状态结果）、`Banner`（用于显示持久性的警告信息）、`AlertDialog`（用于显示需要用户确认的警告信息） 等组件，而最好不要通过 setXXXMessage() 等未封装的方法，alert()、console.log() 等原生方法来实现。

## 前端 UI 架构约定（Material 3）

- 组件来源分两类：MD3 已有的组件（`Button`、`Card`、`Dialog`、`Select`、`Switch`、`Checkbox`、`Radio(s)`、`TextField`、`Tabs`、`List`、`Progress`、`LoadingIndicator` 等）由业务代码**直接从 `material/react` 导入**，不要在 `src/ui` 里再包一层、也不要转出口；`src/ui` 只放 material 没有的缺口组件（Banner、DataTable、Disclosure、NumberField、Pagination、Avatar、Kbd、ScrollShadow、Chip、AdaptiveTabs、ActionMenu、SettingRow、ComboBox、CheckboxGroup、ProgressCircle、toast 命令式桥接），保留原有复合 API 形状；不要新增第二套 UI 库。
- 视觉令牌来自 MD3：`src/theme/` 用种子色生成 `--mtrl-sys-color-*`，`src/index.css` 的 `@theme inline` 把 `text-muted`、`border-separator`、`bg-surface` 等 Tailwind 工具类映射到这些角色上。写新样式时优先用语义类或 MD3 角色变量，不要再引入字面色值。
- 深色模式由 `data-theme-mode` 与 `color-scheme` 驱动；Android 端种子色由 Kotlin 桥读取壁纸色，桌面端可在设置页手动选色，二者互斥，用户手动选色后壁纸不再覆盖。
- material 的组件强制使用 shadow DOM，组件外观只能通过 CSS 自定义属性影响。需要给宿主加布局时用宿主标签（如 `m-button`）或外层容器，不要试图用选择器穿透 shadow root。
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

### WebView 样式兼容

`scripts/webview-compat.ts` 将 Material 的命名容器宽度条件写入 `src/compat/contracts.ts` 定义的元数据。旧 WebView 由 `src/compat/styles.ts` 按实际容器宽度匹配，区分包含和不包含端点的范围。升级 Material 时用 `vp test scripts/webview-compat.test.mjs src/compat/styles.test.ts` 验证组件样式和运行时边界。

## 逻辑页面与返回行为

本项目的“返回”语义以**应用级逻辑导航栈**为准，不以 WebView 的 `window.history` 为准。实现或修改页面导航时遵循以下约定：

### 页面层级

- 首页（`/`）是逻辑导航栈的 root。
- 顶级部件只有四个，宽屏 rail 与窄屏 bar 显示完全相同的入口：首页 `/`、学习 `/study`、生活 `/life`、设置 `/settings`。
- 子页面在路径上带归属前缀：`/study/uooc`、`/study/oj`、`/study/timetable`、`/study/academic`、`/study/enrollment/...`、`/life/campus-network`、`/life/campus-payments/...`。返回层级由路径层级决定（例如从 `/study/uooc` 返回落到 `/study`）。
- 「关于」与「诊断日志」不是独立路由，而是设置页的 tab：`/settings?tab=about`、`/settings?tab=debug`（后者仅在调试模式启用后出现）。
- WebVPN 没有独立页面与入口：需要校外访问的操作在发起前探测，只在确实需要 2FA 时弹出确认 Dialog。
- 功能模块内部通过 tab、筛选器或步骤切换内容，仍属于同一个逻辑页面；这些切换不应制造新的返回层级。
- 功能模块内部再次打开的独立页面或外部门户（例如官方网费页面）才建立新的子逻辑页面或独立窗口。
- OJ 只保留两级：`/study/oj` 是系统选择页，每个 OJ 系统内只有一个逻辑子页；班级选择、测验列表与答题页都是该子页里的 `replace` 状态，系统只有一个班级时自动进入该班级。答题页的返回先收回该班级的测验列表（顶栏返回与 Android 系统返回共用 `src/page-back.ts` 的页内返回处理器），再按一次才离开系统。

生活区的校园卡、电费/查电量和网费分别直达 `/life/campus-payments/card`、`electricity`、`network`（后两项同前缀）。`campus-payments` 是共享布局，旧聚合链接仍按上次访问的服务跳转。三项服务及充电费深链接的直接父页都是 `/life`。仅电费页在查电量和充电费（`recharge`）之间用 `replace` 切换，并激活电量轮询。

### 导航实现规则

- 统一通过逻辑导航 API（如 `LogicalNavigationProvider` / `useLogicalNavigation()`）执行 `push`、`replace`、`back` 和 `canBack`，不要在业务组件中直接依赖 `window.history.back()`。
- 页面内部 tab 或同一功能页的 URL/状态切换使用 `replace`；需要形成新的页面层级时才使用 `push`。
- TanStack Router 的 WebView URL 同步应使用替换语义（`replaceState` 或 memory history），避免把逻辑页面切换写入真实 WebView history。
- 深链接进入功能页时，应补齐逻辑栈上下文（由路径层级推出：`[/, /study, /study/enrollment, 当前页面]`），使返回仍能回到上一层级。
- 单 WebView 内打开网费 fallback 页面时使用 `location.replace()`；不要通过 `location.href` 或普通链接额外堆积 WebView history。
- 需要独立生命周期、取消任务或对应 Android Activity 的外部/门户页面，使用独立 `WebviewWindow` / `FeatureActivity`；关闭后应回到其父逻辑页面并清理关联任务。

UOOC 独立官网窗口在 Android 通过已就绪的父窗口恢复共享会话，再由 `FeatureActivity` 首次加载官网。桌面端在子窗口恢复会话后导航。选课官网和 UOOC 的桌面官网、登录、测验和试卷窗口共用 `szu_core::official_browser::desktop_browser` 注入的 `official_bridge.js`。返回应用通过专用 URL 拦截，仅关闭对应子窗口，不向远程页面开放 IPC。Android 在 UOOC HTTPS 域名、选课直连 `bkxk.szu.edu.cn` 和 HTTPS WebVPN 选课域名 `bkxk.webvpn.szu.edu.cn` 下复用 `NativeWebViewChrome`，不重复注入。两端仅工具栏的网页前进和后退操作网页历史，退出仍走原生窗口或 Activity 返回。

网费窗口复用 `official_bridge.js`，保留 `campus_payments/service.rs` 的导航拦截，使工具栏退出和原有本地返回链接都经过 `close_portal` 清理会话。桌面自动登录期间保留遮罩与手动接管，切换手动模式后在状态栏内显示共享工具栏。网费脚本的离线回归测试随 `vp test` 一起运行。Android 仅为网费源 `https://self.szu.edu.cn` 增加网页历史按钮，继续使用原生返回和刷新。

### 返回入口

- 桌面窗口关闭、Android 系统返回键、应用内页面返回按钮必须调用同一套逻辑返回桥接，保持行为一致。
- 返回按钮应绑定现有 material/React 组件的标准事件（例如 `onClick`），并确认事件链路最终到达原生关闭/返回实现；不要只验证函数被调用。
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

历史验收：应用级逻辑导航栈、memory history、tab `replace`、深链接 root 补齐、独立网费窗口及统一返回桥接已在此前自动化验收中覆盖；Android 真机返回键和真实网费账户流程仍需单独验收。不要把历史结果当作当前改动的验证结果。
