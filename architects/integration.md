# MCP、深链与 WorkBuddy 集成契约

外部教师比较使用 `enrollment_search_courses`，参数可省略。默认大厅展示 FANKC，TJKC 为其本班推荐子集并以推荐标识并入方案内列表；TJKC、FANKC、TYKC 返回全量缓存并在本地分页，其余目录按从 0 起的 page 分页，到 complete 为真停止。在线搜课和查已选在本机会话失效后仅尝试复用同账号设备会话，不发起登录。在线搜课按实际查询范围归属结果；读取期间账号、批次或校区变化时要求重新查询。cache_only 只查本地，不发起设备会话查询；coverage 为 partial 时不可推定学校课程齐全。返回 scope、batch、term、campus、query、courses 和已有 ranking，不返回账号、成绩、任务或凭据。课程的 nature 表示性质，recommended 表示本班推荐已匹配，未匹配不代表已排除。

选课优选先调用 `enrollment_get_training_plan`。它复用学业门户方案，投影出模块、要求学分和课程性质，不返回成绩、修读记录或学生身份，不触发重算。`your-szu-life://data/enrollment/training-plan` 使用相同投影，只读缓存，缺失返回 `null`。课程查询中 `studentCampus` 是学校档案默认校区，`campus` 是目录校区代码，`courses[].teachingCampuses` 是可确认的实际授课校区；空值不能用查询校区补齐。`crossCampus` 表示与学生默认校区是否不同，无法确认时为 `null`，不是相邻课程换校区的判定。`groupId` 为学校课程号，不用异号同名合并评价。外部搜索不得带学生身份、成绩或个人课表。

`enrollment_set_course_reviews` 使用相同的 scope、batch，本地原子更新列出的目标，支持 `change.action=set` 与 `clear`。课程组目标以 `groupId` 标识；教学班目标须原样回传 id、code、teacher。评价为纯文本结论、公开 HTTP(S) 来源及 `insufficientEvidence`。查询只附当前结果匹配的 `groupReview` 与 `classReview`，不会将已换教师的评价移给新班。评价与 AI 排序都只修改本地展示，不执行选退课。

`enrollment_set_course_order` 接收同一范围的 scope、batch 和按优先级排列的 entries，整份覆盖，空数组清除。每项原样回传 id、code、teacher，可选 color 和 note。颜色枚举为 green、blue、orange、red、purple，注释限 200 字单行文本。至多 500 项，重复、跨范围、未知教学班或教师已变化时整份拒绝。仅改变本地展示建议。屏蔽、置顶和真实选退仍由用户在应用内控制，AI 建议不可覆盖用户的隐藏或置顶决定。

`enrollment_get_snapshot` 返回批次阶段、学校记录与本地 plan。预选的 rank 表示待抽签志愿位，reserve 为本地备选；手动选定的历史批次标记为只读浏览，不会用按学号全局返回的当前选课记录核销其本地状态。未决抢课任务留在原历史工作区，不阻止切回当前批次。`enrollment_search_courses` 返回 firstCount、capacity、conflict 和 testIds 等班级信息。志愿应用、退课和换班涉及消耗选退次数或失去名额，仅通过应用内确认执行。

课表资源和 `timetable_get_snapshot` 共享序列化。学期课程的可选 `clock` 为本地午夜起的起止分钟对，优先于作息推算。节次可超出 14，仅有时刻时节次可为 0。

> 本文件是 AGENTS.md 的强制专项规范。阅读 [INDEX.md](INDEX.md) 定位相关源码；修改相应实现时同步维护本文。

## MCP 服务规范与检查清单

本项目为所有核心业务能力提供本地公开的 Model Context Protocol (MCP) 服务，支持外部大模型客户端（如 Cursor、Claude Desktop 等）及内部 `rig-core` 智能体调用。

在开发、重构或新增任何业务功能模块时，必须遵守以下规范：

### 1. 强制同步检查规则

- **新增业务功能时**：除了提供前端 UI、路由与 Tauri commands 之外，**必须同步检查并提供对应的 MCP 工具（Tool）或资源（Resource）实现**。若该功能不需要对 AI 开放，必须在代码提交说明中显式给出技术理由。
- **修改现有功能接口时**：若变更了数据结构或业务逻辑，必须同步更新 app crate `src-tauri/src/mcp/features/<功能>.rs` 中的工具实现、参数 Schema 与文档描述。

### 2. 实现与技术选型约定

- **协议框架**：统一使用 `rmcp` 宏体系（`#[rmcp::tool]` 与 `#[rmcp::tool_router]`），参数统一封装于 `rmcp::handler::server::wrapper::Parameters<T>`。
- **端口与安全限制**：所有需要监听本机回环端口的本地服务统一由 `src-tauri/crates/szu-core/src/ports` 分配，端口段互不重叠：MCP `53901..=54000`、aria2 RPC `54001..=54100`、JXXK 录像下载入口 `54101..=54200`、设备自组网 `54201..=54300`。MCP 优先使用设置中持久化的端口（`mcp.port`），被占用时切换到段内其它端口、永久保存新端口并通过 `app://port-notice` 弹模态框告知；任一端口段耗尽时记录 `log::error!` 并同样弹模态框。所有服务**仅监听本地回环地址 `127.0.0.1` / `localhost`**，绝对禁止对外网或局域网广播。显式例外是所有 EasyTier 实例（公共中继与功能实例）都开放两组协议监听端口（同一端口号只承载不同底层传输：tcp+udp 一组、ws+quic 一组，绑 `0.0.0.0` 才能被对端直连/打洞，端口由 `ports` 的 Mesh 段互异分配）；功能实例另外经进程内 `ring://` 连本机公共中继做预热，并直连 `easytier-peers.json` 的 rendezvous（账号网络只跨一层 foreign，见 [network.md](network.md)）。安全性由网络密钥与 secure-mode 承担。
- **协议 URI Scheme 规范**：所有通过协议暴露的端点统一注册为 `your-szu-life://`，并严格区分两大 route 空间：
  - `your-szu-life://page/...`：用于控制客户端打开/激活特定前端页面（如 `page/study/uooc`。生活区在 `page/life/campus-payments/` 下保留 `card` 校园卡、`network` 网费、`electricity` 查电量和 `recharge` 充电费四个地址）。`page/pair-login?secret=<64hex>` 是远程授权登录的一次性邀请，由新设备的二维码或设置页产生；它**不加入** MCP `open_page` 列表，secret 也不得写进路由、WebView URL 或日志。
  - `your-szu-life://data/...`：用于传递与订阅结构化数据/MCP Resources 资源（如 `data/auth/profile`, `data/electricity/status` 等）。
- **类型契约**：所有工具入参和出参必须 `derive(Serialize, Deserialize, schemars::JsonSchema)`，并提供清晰详尽的中文描述字段，杜绝任何未定义结构或无提示的 JSON Value。
- **子路由导出**：工具胶水统一放在 app crate 的 `src-tauri/src/mcp/features/<功能>.rs`（导出命名的 `pub(crate) fn xxx_tools(...) -> ToolRouter`），并在 `src-tauri/src/mcp/server.rs` 中合并接入全局路由器。`rmcp` 的 `ToolRouter<H>` 由处理者类型决定，所有工具必须与 `UnifiedSzuMcpService` 处在同一个 crate，因此**不要**把 MCP 工具胶水分散回各功能 crate。
- **内部智能体互通**：所有 MCP 工具必须兼容 `rig-rmcp`，确保应用内置的 `rig-core` 智能体能够通过 `tools_from_server` 直接动态挂载并使用。

### 3. 开发验收检查清单 (Checklist)

每次提交功能前，逐项检查：

- [ ] 已创建或更新 `src-tauri/src/mcp/features/<功能>.rs`（通用 UI 工具则见 `tools.rs`），并在 `server.rs` 完成工具注册。
- [ ] 工具名称符合命名规范（`<module>_<action>`，如 `uooc_search_qa_bank`）。
- [ ] 工具入参均已实现 `schemars::JsonSchema`，且字段具有明确的注释描述。
- [ ] 若涉及页面跳转或数据快照，已分别在 `your-szu-life://page/...` 与 `your-szu-life://data/...` 下补充对应 URI 契约。
- [ ] 运行 `cargo test --workspace --manifest-path src-tauri/Cargo.toml` 验证 MCP 单元测试与 Schema 生成。
- [ ] 本地 MCP 服务（Streamable HTTP 与 stdio）能够正常返回该工具的调用结果。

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
