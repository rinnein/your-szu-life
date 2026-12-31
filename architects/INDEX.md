# 泥深（Your SZU Life）项目索引

选课大厅筛选见 `src/enrollment/CatalogFilters.tsx`，目录缓存和分页策略见 `src-tauri/crates/szu-enrollment/src/enrollment/{client,cache,live,catalog}.rs`；课程组 AI 排序和提示校验见 `src/enrollment/catalog-view.ts`。后端 `src-tauri/crates/szu-enrollment/src/enrollment/catalog.rs` 管理课程查询、屏蔽和外部排序，MCP 入口为 `src-tauri/src/mcp/features/enrollment.rs`；培养方案投影见 `src-tauri/crates/szu-enrollment/src/enrollment/academic.rs`，课程组与教学班评价的契约和工作区写回见同目录的 `catalog_reviews.rs` 与 `catalog.rs`。

本科选课入口见 `src/enrollment/CatalogPage.tsx`。`course-groups.ts` 归并教学班，`CourseDetails.tsx` 展示课组与冲突，`EnrollmentChoice.tsx` 和 `VolunteerPlan.tsx` 处理普通选课与暂存。`SelectedPage.tsx` 经 enrollment index 路由传递课程类别和关键词以比较换班。Rust 的 `src-tauri/crates/szu-enrollment/src/enrollment/plan.rs` 负责志愿对账与跨轮队列，`live.rs` 负责可见页面的目录刷新与独立准入复查，`contract.rs` 后台发现选退接口。
选课页的 `src/enrollment/EnrollmentLayout.tsx` 注册菜单导航，`src/enrollment/TimetablePage.tsx` 提供独立课表及大厅只读试排，复用 `src/timetable/TimetableGrid.tsx`。按分钟定位、重叠分栏见 `src/timetable/TimetableGrid.tsx`，非标准排课解析见 `src/enrollment/model.ts`、`src/timetable/periods.ts` 和 `src-tauri/crates/szu-enrollment/src/enrollment/academic.rs`。

验证码手动接管入口为 `src/enrollment/CaptchaInput.tsx` 和 `src/oj/OjCaptchaInput.tsx`。选课登录协作见 `src-tauri/crates/szu-enrollment/src/enrollment/peers.rs`，复用 `src-tauri/crates/szu-mesh/src/mesh/enrollment_peers.rs` 的账号内对等接口。选课后台重登与 OJ 缓存读取契约见 [backend.md](backend.md)，设备间会话边界见 [network.md](network.md)。

> 项目架构与源码定位的入口；不是 API 合约。开发、重构或排查前先查阅本索引，再阅读对应的专项契约和源码。通用强制规则以 [AGENTS.md](../AGENTS.md) 为准；代码路径、实际依赖及版本以当前源码和 manifest 为准。

## 0. 按任务选择必读契约

| 改动范围                                               | 必读文件                                                         |
| ------------------------------------------------------ | ---------------------------------------------------------------- |
| Web UI、样式、状态、路由、返回、Android WebView/系统栏 | [frontend.md](frontend.md)                                       |
| Rust crate、Tauri 命令、存储、构建、测试、发布         | [backend.md](backend.md)                                         |
| EasyTier、同账号同步、校园网访问、配对授权             | [network.md](network.md)（涉及端口或 MCP 同时读 integration.md） |
| MCP 工具/资源、端口、深链、WorkBuddy、外部集成         | [integration.md](integration.md)                                 |

多层变更必须阅读所有相关契约，专项文件并非可选建议。提交前对照 Git diff 复核本索引；发生路径、模块、路由、依赖、跨层入口、契约或验证方式变化时，在同一次提交中更新相应索引及契约。没有索引影响的纯内部改动无需为了刷新日期制造空改动。

## 1. 先从这里开始

| 问题                                    | 入口                                                                                                                                                                                                                                                                 |
| --------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 产品目标、功能、安装                    | [README.md](../README.md)                                                                                                                                                                                                                                            |
| 开发规范、跨平台限制、MCP 同步、UI 约定 | [AGENTS.md](../AGENTS.md)                                                                                                                                                                                                                                            |
| 前端构建与依赖                          | [package.json](../package.json)、[vite.config.ts](../vite.config.ts)、[pnpm-workspace.yaml](../pnpm-workspace.yaml)                                                                                                                                                  |
| Web 应用启动                            | [src/main.tsx](../src/main.tsx) → [src/app.tsx](../src/app.tsx) → [src/router.tsx](../src/router.tsx) → [src/routes/__root.tsx](../src/routes/__root.tsx)                                                                                                            |
| 路由与导航                              | [src/routes/](../src/routes/)、[src/logical-navigation.tsx](../src/logical-navigation.tsx)、[src/logical-history.ts](../src/logical-history.ts)、[src/deep-link.ts](../src/deep-link.ts)；`routeTree.gen.ts` 为生成物                                                |
| Rust 入口和状态注册                     | [src-tauri/src/main.rs](../src-tauri/src/main.rs) → [src-tauri/src/lib.rs](../src-tauri/src/lib.rs) → [src-tauri/src/app.rs](../src-tauri/src/app.rs)                                                                                                                |
| 后端 workspace 与 crate 依赖            | [src-tauri/Cargo.toml](../src-tauri/Cargo.toml)、[src-tauri/crates/](../src-tauri/crates/)、[crates/README.md](../src-tauri/crates/README.md)                                                                                                                        |
| Tauri IPC 权限与构建注册                | [src-tauri/src/app.rs](../src-tauri/src/app.rs) 的 `generate_handler!`、[build.rs](../src-tauri/build.rs)、[permissions/default.toml](../src-tauri/permissions/default.toml)、[capabilities/](../src-tauri/capabilities/)、[src/tests.rs](../src-tauri/src/tests.rs) |
| 外部 MCP 服务                           | [src-tauri/src/mcp/](../src-tauri/src/mcp/)、[src/McpSettings.tsx](../src/McpSettings.tsx)                                                                                                                                                                           |
| 跨平台原生代码                          | [src-tauri/src/desktop/](../src-tauri/src/desktop/)、[Android Kotlin](../src-tauri/gen/android/app/src/main/java/in/rinne/your_szu_life/)、[tauri.conf.json](../src-tauri/tauri.conf.json)                                                                           |
| 构建、发布、自动化                      | [.github/workflows/](../.github/workflows/)、[.cnb.yml](../.cnb.yml)、[.ci/](../.ci/)、[scripts/](../scripts/)                                                                                                                                                       |

### 架构概览

```text
React + TypeScript + TanStack Router
  ├─ routes/ → 页面/业务模块 → 共享 UI、主题、导航、应用级桥接
  └─ Tauri API invoke / events / channel
        ↓
Tauri 2 应用组合根（src-tauri/src/app.rs）
  ├─ 注册窗口与原生插件、启动流程、状态、命令
  ├─ Rust 功能/基础 crate（src-tauri/crates/）
  ├─ MCP：统一服务 + 功能工具适配 + 资源
  └─ 桌面/Android 平台桥接
```

前端采用 Vite+、Material 3 Web Components（`material/react`）、Tailwind CSS 与 Motion。Rust 使用 Cargo workspace，各功能 crate 持有业务命令、状态和数据模型；SQLite、凭据、网络代理等共用机制归 `szu-core`。应用版本以 `package.json` 为唯一来源。

## 2. 业务功能定位（页面 → 后端 → 外部 MCP）

以下后端路径相对 `src-tauri/crates/`；MCP 功能适配相对 `src-tauri/src/mcp/features/`。表中没有单独路由的功能通常作为设置面板、组件或应用级服务存在。

| 功能                            | 前端入口/模块                                                                                                                                                       | Rust 后端                                                                           | MCP 适配                                     |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- | -------------------------------------------- |
| 首页、今日课表、待办日历        | `src/HomePage.tsx`、`src/home-schedule/`                                                                                                                            | `szu-timetable/`、`szu-todos/`                                                      | `timetable.rs`、`todos.rs`                   |
| 课表、上课时间、课程详情        | `src/TimetablePage.tsx`、`src/timetable/`                                                                                                                           | `szu-timetable/`                                                                    | `timetable.rs`                               |
| 选课、学业完成、成绩、考试      | `src/enrollment/`、`src/routes/study/enrollment*.tsx`、`academic.tsx`、`grades.tsx`、`exams.tsx`                                                                    | `szu-enrollment/`                                                                   | `enrollment.rs`                              |
| 教学评价                        | `src/evaluation/`                                                                                                                                                   | `szu-enrollment/`                                                                   | `evaluation.rs`                              |
| OJ 题库与刷题伴侣               | `src/oj/`                                                                                                                                                           | `szu-oj/`                                                                           | `oj.rs`                                      |
| 畅课 LMS                        | `src/lms/`                                                                                                                                                          | `szu-lms/`                                                                          | `lms.rs`                                     |
| UOOC 课程、考核、题库、AI       | `src/uooc/`（`courses/`、`assessments/`、`quiz/`、`bank/`、`settings/`、`state/`）                                                                                  | `szu-uooc/`（`uooc/quiz/`、`uooc/ai/`）、`szu-ai/`                                  | `uooc.rs`                                    |
| 签到与打卡                      | `src/signin/`、`src/qr-scan/`                                                                                                                                       | `szu-signin/`、`szu-lms/`、`szu-mesh/`                                              | `signin.rs`                                  |
| 监察巡课/直播/回放、下载        | `src/patrol/`                                                                                                                                                       | `szu-jxxk/`、`szu-download/`                                                        | `jxxk.rs`、`file_manager.rs`                 |
| 校园网                          | `src/CampusNetworkPage.tsx`、`src/StaffNetworkPanel.tsx`                                                                                                            | `szu-core/src/campus_network/`                                                      | `campus_network.rs`                          |
| 生活区校园卡、电费/查电量、网费 | `src/LifePage.tsx`、`src/routes/life/campus-payments/`、`src/CampusPayments*Page.tsx`、`src/ElectricityDetails.tsx`、`src/electricity.ts`、`src/campus-payments.ts` | `szu-core/src/campus_payments/`                                                     | `campus_payments.rs`                         |
| 账号与统一认证                  | `src/auth.tsx`、`src/account-cache.ts`、`src/ProfileForm.tsx`、`src/onboarding/AuthStep.tsx`                                                                        | `szu-core/src/auth/`、`storage/`、`webview_cookies/`                                | `auth.rs`                                    |
| 初始化向导                      | `src/onboarding/`（`OnboardingGate.tsx`、`wizard-machine.ts`、`registry.tsx`、`api.ts`）                                                                            | `szu-core/src/onboarding/`                                                          | `onboarding.rs`                              |
| 同账号设备同步、设备网络        | `src/SettingsSync.tsx`、`src/CampusAccessSettings.tsx`、`src/NetworkSettings.tsx`                                                                                   | `szu-mesh/src/mesh/`、`settings_sync/`、`szu-core/src/netproxy/`                    | `mesh.rs`、`settings_sync.rs`、`netproxy.rs` |
| 配对登录                        | `src/pair-login/`、`src/routes/pair-login.tsx`                                                                                                                      | `szu-mesh/src/mesh/pair_login/`                                                     | 不对外暴露配对凭据                           |
| AI Provider、模型配置           | `src/ai/`                                                                                                                                                           | `szu-ai/src/`                                                                       | 全局配置及 UOOC 功能工具见 MCP 源码          |
| OCR、本地与嵌入模型             | `src/OcrModelSettings.tsx`、`src/EmbeddingModelSettings.tsx`、`src/LocalModelSettings.tsx`                                                                          | `szu-runtime/src/`、`szu-download/`                                                 | `ocr.rs`、`embedding_model.rs`               |
| 通知中心                        | `src/notifications/`、`src/NotificationSettings.tsx`                                                                                                                | `szu-core/src/notification/`                                                        | `notification.rs`                            |
| 设置、外观、权限、存储          | `src/SettingsPage.tsx`、`src/*Settings.tsx`                                                                                                                         | `szu-core/src/settings/`、`appearance/`、`permissions/`、`storage/`、`preferences/` | `settings.rs`、`appearance.rs`               |
| 公告、更新、贡献者              | `src/app-content/`、`src/AboutPage.tsx`                                                                                                                             | `szu-app-content/`、`szu-download/`                                                 | `app_content.rs`                             |

UOOC 课程列表与题库同步共用 `szu-uooc/src/uooc/model.rs` 的 `is_active_course`。状态 34 保留至结课后一个自然月（北京时间，含截止日），按复习模式处理。独立官网窗口见同目录 `mod.rs` 的 `open_official_site`。

选课的“打开学校官网”入口见 `szu-enrollment/src/enrollment/official.rs`。网费入口见 `szu-core/src/campus_payments/service.rs`，登录遮罩及接管逻辑见同目录 `page.js`，`vp test` 通过 `vite.config.ts` 显式收集其 `page.test.js`。网费、选课和 UOOC 共用桌面工具栏 `szu-core/src/official_browser.rs` 与 `official_bridge.js`，Android 复用 `NativeWebViewChrome.kt`，返回约定见 [frontend.md](frontend.md)。

监察巡课播放页 `src/patrol/WatchPage.tsx` 由 `useWatchSources.ts`（画面地址与静默换签）、`PlayerTile.tsx`（单画面播放与断流恢复）、`AngleToolbar.tsx`、`DownloadSection.tsx` 组成；多画面同步 `artSync.ts` 仅用于回放。`jxxk_fetch_media` 失败时返回 `MediaError { kind, status, message }`（`szu-jxxk/src/jxxk/stream.rs`），由 `mediaLoader.ts` 映射为 hls.js 状态码。

## 3. Rust workspace：crate 地图

此表的内部运行依赖来自当前 `Cargo.toml`（省略纯构建依赖）；crate 名为进入对应的 `src-tauri/crates/<名称>/` 的路径。

| Crate               | 主要职责                                               | 内部运行依赖                    |
| ------------------- | ------------------------------------------------------ | ------------------------------- |
| `szu-build-support` | 构建期平台 cfg、环境注入                               | 无                              |
| `szu-core`          | 公共平台能力、数据库、认证、网络、设置、通知、资源代理 | 无                              |
| `szu-ai`            | 全局 AI Provider、协议检测、模型工厂                   | core                            |
| `szu-download`      | aria2、统一文件管理和下载                              | core                            |
| `szu-runtime`       | 本地模型、OCR、嵌入模型                                | core, download                  |
| `szu-app-content`   | 公告、更新、贡献者                                     | core, download                  |
| `szu-enrollment`    | 选课、学业门户                                         | core, runtime                   |
| `szu-jxxk`          | 监察巡课、媒体拉流与下载                               | core, download                  |
| `szu-lms`           | LMS 课程、待办、点名                                   | core                            |
| `szu-oj`            | OJ 与编程题                                            | core, runtime                   |
| `szu-uooc`          | UOOC 课程与考核、答题                                  | core, ai                        |
| `szu-mesh`          | EasyTier、配对、设置同步与选课会话协作                 | core, enrollment, oj, uooc      |
| `szu-signin`        | 签到、打卡、共享房间                                   | core, lms, mesh                 |
| `szu-timetable`     | 课表与上课节次                                         | core, enrollment, lms, signin   |
| `szu-todos`         | 跨业务待办聚合                                         | core, enrollment, lms, oj, uooc |

### `szu-core` 快速查找

- 会话：`auth/{commands,service,session,refresh,recovery}.rs`、`webview_cookies/`、`storage/vault.rs`。
- 网络：`netproxy/{reachability,campus_access,dns,system}.rs`、`campus_network/`；校园网配置位于仓库根 `campus-network.json`，组网配置见 `easytier-peers.json`。实际路由策略以 `AGENTS.md` 和当前源码为准。
- 持久化：`migrations/db.rs`、`preferences/`、`storage/`、`settings.rs`；功能级迁移在相应 crate 模块内。
- 平台基础：`app_paths.rs`、`device.rs`、`ports/`、`permissions/`、`location/`、`platform_tls.rs`；与桌面/Android 原生桥联合实现。
- 启动与通知：`startup/`、`onboarding/`、`notification/`、`activity/`、`logging.rs`。

## 4. 前端横切层与重要边界

| 关注点                              | 文件/目录                                                                                                                                      |
| ----------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| 全局 Provider、认证闸门和应用级桥接 | `src/routes/__root.tsx`、`src/AppBridges.tsx`、`src/auth.tsx`、`src/onboarding/OnboardingGate.tsx`                                             |
| 应用外壳、顶栏、导航、页面容器      | `src/shell/AppChrome.tsx`、`TopAppBar.tsx`、`AppNavigation.tsx`、`PageSurface.tsx`、`destinations.ts`                                          |
| 页面历史、返回、深链与转场          | `src/logical-navigation.tsx`、`src/logical-history.ts`、`src/page-back.ts`、`src/deep-link.ts`、`src/motion/`、`src/AndroidBackNavigation.tsx` |
| Material 3 主题和全局样式           | `src/theme/`、`src/index.css`、`src/ui/`（MD3 缺口组件；现存 MD3 组件直接从 `material/react` 导入）                                            |
| 状态与并发交互                      | `src/async-state.ts`、`src/use-pending.ts`、各业务目录自己的 state/hooks                                                                       |
| Tauri 桥、兼容层                    | `src/tauri-channel.ts`、`scripts/webview-compat.ts`、`src/compat/`、`src/shell/native-chrome.ts`、`src/DownloadSession.tsx`                    |
| 搜索、资源、演示                    | `src/command-palette/`、`src/resources/`、`src/demo/`                                                                                          |
| 测试工具                            | `src/test-setup-element-internals.ts`、`src/ui/testing.ts`，同目录的 `*.test.ts(x)`                                                            |

## 5. Tauri IPC、MCP 与平台联动

- 页面请求的追踪路径：前端业务调用 `invoke` → `src-tauri/src/app.rs` 的 handler → 功能 crate 中的 `#[tauri::command]` / 服务 / 数据模型。
- 命令变更时检查 app handler、`src-tauri/build.rs` AppManifest、`src-tauri/permissions/default.toml` 和 `src-tauri/src/tests.rs` 的守卫测试。
- MCP 统一入口 `src-tauri/src/mcp/{mod,server,service,tools,resources}.rs`；功能适配 `features/`；内部模型桥 `rig_adapter.rs`。功能工具胶水集中在 app crate 的 `features/`；命令、数据模型、MCP 参数 Schema 与实际业务接口保持同步。详见 [integration.md](integration.md)。
- 深链页面与资源分别使用 `your-szu-life://page/...` 和 `your-szu-life://data/...`；契约及安全限制见 [integration.md](integration.md)。配对授权凭据不纳入 MCP 工具、资源或日志。
- WorkBuddy 外部插件：[workbuddy/README.md](../workbuddy/README.md)、`workbuddy/plugins/your-szu-life/`，MCP 客户端、桥与状态客户端在 `bin/lib/`，文档在 `skills/your-szu-life/references/tool-workflows.md`。状态契约在 `src-tauri/src/integration.rs`。
- Android 原生入口 `src-tauri/gen/android/app/src/main/java/in/rinne/your_szu_life/MainActivity.kt`：WebView/导航（`NativeWebViewChrome.kt`、`ApplicationBackPolicy.kt`）、Cookie 与认证、通知及权限桥、签到与课表相关系统服务。测试在 `app/src/test/` 与 `app/src/androidTest/`。桌面端组合逻辑位于 `src-tauri/src/desktop.rs` 与 `desktop/`，Linux 打包资源位于 `src-tauri/linux/`。

## 6. 开发与验证指令

从仓库根运行；优先限定受影响模块，不盲目启动完整构建。

```sh
vp install                     # 依赖变化或拉取更新后
vp check                       # 前端检查
vp test                        # 前端测试
vp run build                   # TypeScript + Vite 构建
cargo check --workspace --manifest-path src-tauri/Cargo.toml
cargo test --workspace --manifest-path src-tauri/Cargo.toml
cargo test -p szu-uooc --manifest-path src-tauri/Cargo.toml
vp run workbuddy:test           # WorkBuddy 插件测试
vp run workbuddy:build          # WorkBuddy 插件构建
```

涉及平台相关功能时，按 [backend.md](backend.md) 的当前桌面平台、Android aarch64 和 CI 约束做针对性验证；UI、逻辑导航和 MCP 的额外验收见对应专项契约。

### 无需完整读取仓库的检索方法

```sh
# 入口与路由
rg --files src/routes
# 前端 IPC 调用、Rust 命令注册、后端实现
rg -n 'invoke\b' src/<功能目录>
rg -n 'generate_handler|tauri::command' src-tauri/src src-tauri/crates
# MCP 工具与资源适配
rg -n 'tool|resource' src-tauri/src/mcp/features/<功能>.rs
# 精确定位某个符号的源码及测试
rg -n '<符号名>' src src-tauri/crates src-tauri/src
# 仅列 Git 追踪文件（排除依赖缓存、构建产物和未跟踪配置）
git ls-files
```

## 7. 索引维护清单

- 新增、重命名或删除前端路由/功能、后端 crate/模块、IPC/MCP/深链入口时同步调整第 1–5 节。依赖关系以各 crate 的 `Cargo.toml` 为准，路由以 `src/routes/` 为准。
- 变更构建、测试、平台、发布流程时同步维护第 6 节及对应专项契约。
- 将稳定的架构决策、边界、特有回归原因更新至 `architect/` 的相应专项文档；不要重复抄到多个文件。一次性调查、实验和样例应留在本地 `docs/`（仓库忽略该目录）。
- 检查新链接和关键路径存在、文件可被 Git 跟踪（不依赖 `.gitignore` 中的本地目录），并与源码变更一起提交。不要将凭据、个人数据、运行日志或生成产物纳入索引。
