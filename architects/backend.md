# Rust workspace、构建与测试契约

TJKC、FANKC、TYKC 全量逐页拉取并缓存，按 totalCount 或末页判断完整；XGXK、FAWKC、FXKC、MOOC 保持按页拉取。全量目录统一缓存于空关键词第 0 页，筛选在本地执行，刷新失败不覆盖旧缓存。前台轮询跳过全量目录请求，但仍单独检查当前学生的批次准入。

选课目录在展开 tcList 时保留父级 courseNatureName。TJKC 目录按账户、学期、批次、校区匹配教学班 ID 和教师，推荐目录更新后使内存索引失效。工作区 catalogPrefs 持久保存随机 scope、屏蔽组、AI 排序及课程组/教学班评价。评价批量校验后整体落盘，共用工作区发布路径；旧缓存无评价时保持空集合。学校档案的默认校区独立于用户手动切换的目录校区。培养方案的 MCP 投影复用学业门户方案读取，不触发学业重算。enrollment_command 的 muteGroup 校验 context，按课程号或规范化同名关系处理整组。catalog.rs 使用 workspace 中已有的 schemars 生成 MCP 类型。独立查询只写课程缓存，不切换大厅查询；展示偏好在写入成功后推送，不提交选退或改变任务优先级。

本科选课复用 `enrollment_command`。`saveDraft`、`discardDraft`、`applyDraft`、`selectOnce` 校验工作区 context。`volunteerRanks` 读取可用志愿位。`live` 按窗口标签登记可见性，通过已有 Channel 广播 Snapshot。个人准入以学生信息接口为准，不使用公共批次公告作判据。已核验结果可在同一会话内短时复用于页面入口和目录读取；尚在初始化时独立复查准入。批次上下文与准入一起发布，官网选退端点发现后台执行，不阻塞发布。`plan` 随工作区 JSON 保存，旧快照按默认值读取。志愿比较包含关联实验班编号；异步拒绝仅在单个已受理请求可归属时解锁。手动历史批次只读，且不使用仅按学号返回的学校选课结果覆盖历史工作区；未决任务保留在历史工作区，但不阻止离开该只读批次。所有写入和草稿删除都受只读守卫约束。协议、固定志愿位和跨轮承接在 `cargo test -p szu-enrollment --manifest-path src-tauri/Cargo.toml` 验证。

进入选课页面时，若本机没有近期核验通过的会话，先尝试复用同账号设备的学校会话；MCP 在线搜课和查已选在本机会话失效后也可复用，但不发起登录。接管前以学校学生信息接口核对账号，不复用 WebVPN 网关凭据；会话接管后不提交旧验证码挑战。当前可写批次有未决选退或志愿提交时，不允许手动切换批次或切换访问模式，以保留对账范围；等待认证后的自动恢复按账号隔离。启用设备同步时，后台恢复只能由抢课主设备发起新登录。后台重登遇到验证码识别失败或提交拒绝时暂停任务，手动验证成功后可恢复。选课与 OJ 的 OCR 均对同一张图片多轮尝试变换与概率匹配，不因单次识别失败自动刷新挑战；选课自动登录在同图策略耗尽后最多更换三次验证码重试。OJ 的 `get_oj_captcha` 在 `refresh=false` 时只读缓存，缺失返回 `null`，`refresh=true` 时从站点获取新图。验证码提交消费令牌，失败后不请求替代挑战。OJ 等待手填验证码时，提醒扫描只处理缓存。

本科 eHall 学期课表保留第 14 节之后的排课。可选的 `SemesterCourse.clock` 是从 `KSSJ/JSSJ` 解析的本地起止分钟对，旧缓存缺省。仅有时刻时节次可以为 0。

> 本文件是 AGENTS.md 的强制专项规范。阅读 [INDEX.md](INDEX.md) 定位相关源码；修改相应实现时同步维护本文。

后端实现过程中，所有数据处理如果有成熟的处理库与框架的，最好向我询问是否安装这些库来简化实现。

## 平台与构建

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

- 依赖必须保持单向无环；新增功能优先归入现有 crate。当前 crate 职责和依赖关系见 [INDEX.md](INDEX.md)；具体依赖以各 Cargo.toml 为准。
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
- 命令注册：`#[tauri::command]` 跟随模块留在各自 crate，`src-tauri/build.rs` 的
  `AppManifest` 命令表、`permissions/default.toml` 与各 `commands.rs` 仍由
  `src/tests.rs` 的命令名守卫测试交叉校验。
- `build.yml` 的 `on.push.paths` 是 canary 构建触发的 allowlist，只列真正进入产物的
  输入。根目录新增通过 `include_str!` / `emit_embedded_env()` 编进二进制的静态资产
  （如 `campus-network.json`、`easytier-peers.json`、`periods.json`）时，必须同步把该
  文件加进这份列表，否则改了资产却不会触发重新打包。tag push 不评估路径过滤器，
  正式版不受影响。

## 长耗时测试的处置顺序

写测试/执行测试时，如果发现有耗时极长的情况：

1. 先检查测试逻辑是否正确，是否有死循环或无限等待的情况，如果是测试逻辑问题，先修复测试逻辑再执行测试。
2. 如果测试逻辑没有问题，检查是否是因为测试中使用了网络请求或其他外部依赖导致的耗时过长，如果是这种情况，考虑使用mock或stub来替代真实的网络请求或外部依赖。
3. 如果测试逻辑和外部依赖都没有问题，检查是否是因为测试数据量过大导致的耗时过长，如果是这种情况，考虑使用更小的数据集或优化测试数据的生成方式。
4. 如果以上都没有问题，考虑使用异步测试或并行测试来提高测试效率，或者将耗时的测试拆分成多个小的测试用例。
5. 如果还是有超时，但测试本身具有不可代替的必要性，则默认允许在测试中使用 `#[ignore]` 来跳过该测试，但必须在测试函数上添加明确的注释说明为什么需要忽略该测试，以及在什么情况下可以取消忽略。
