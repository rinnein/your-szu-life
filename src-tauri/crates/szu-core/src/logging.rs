use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::SystemTime,
};
use tauri::AppHandle;

#[cfg(target_os = "android")]
mod android;

pub const APP_LOG_PREFIX: &str = "your-szu-life";
pub const EASYTIER_LOG_PREFIX: &str = "your-szu-life-easytier";
const MAX_STARTUP_BUFFER_BYTES: usize = 256 * 1024;
const MAX_LOG_SIZE_BYTES: u64 = 10 * 1024 * 1024; // 10MB
const MAX_RETENTION_DAYS: i64 = 7;

/// 每条日志写入哪个文件。EasyTier 通过 `tracing/log` 转发进全局 logger，按 target 前缀分流。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Main,
    Easytier,
}

impl LogKind {
    fn prefix(self) -> &'static str {
        match self {
            LogKind::Main => APP_LOG_PREFIX,
            LogKind::Easytier => EASYTIER_LOG_PREFIX,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogFileInfo {
    pub name: String,
    pub size_bytes: u64,
    pub modified_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogInfo {
    pub today_log_path: String,
    pub easytier_log_path: String,
    pub log_dir: String,
    pub total_size_bytes: u64,
    pub file_count: usize,
    pub current_level: String,
    pub available_levels: Vec<String>,
    pub files: Vec<LogFileInfo>,
}

pub struct LogState {
    pub log_dir: OnceLock<PathBuf>,
    inner: Mutex<WriterInner>,
    easytier_inner: Mutex<WriterInner>,
    active_level: AtomicU8,
}

struct WriterInner {
    current_date: Option<String>,
    current_file: Option<File>,
    startup_buffer: Vec<u8>,
}

pub struct DailyLogWriter {
    state: Arc<LogState>,
    kind: LogKind,
}

impl Write for DailyLogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut inner = self
            .state
            .inner_for(self.kind)
            .lock()
            .map_err(|e| io::Error::other(e.to_string()))?;

        if let Some(log_dir) = self.state.log_dir.get() {
            let today = today_date_str();
            let need_new_file =
                inner.current_date.as_deref() != Some(&today) || inner.current_file.is_none();

            if need_new_file {
                inner.current_file = None;
                if !log_dir.exists() {
                    let _ = fs::create_dir_all(log_dir);
                }
                let file_path = log_dir.join(format!("{}_{}.log", self.kind.prefix(), today));
                match OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&file_path)
                {
                    Ok(mut file) => {
                        if !inner.startup_buffer.is_empty() {
                            let _ = file.write_all(&inner.startup_buffer);
                            inner.startup_buffer.clear();
                        }
                        inner.current_file = Some(file);
                        inner.current_date = Some(today);
                        let _ = auto_cleanup(log_dir);
                    }
                    Err(e) => {
                        return Err(e);
                    }
                }
            }

            if let Some(file) = &mut inner.current_file {
                file.write_all(buf)?;
            }
        } else if inner.startup_buffer.len() < MAX_STARTUP_BUFFER_BYTES {
            inner.startup_buffer.extend_from_slice(buf);
        }

        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut inner = self
            .state
            .inner_for(self.kind)
            .lock()
            .map_err(|e| io::Error::other(e.to_string()))?;
        if let Some(file) = &mut inner.current_file {
            file.flush()?;
        }
        Ok(())
    }
}

impl LogState {
    fn inner_for(&self, kind: LogKind) -> &Mutex<WriterInner> {
        match kind {
            LogKind::Main => &self.inner,
            LogKind::Easytier => &self.easytier_inner,
        }
    }
}

static GLOBAL_LOG_STATE: OnceLock<Arc<LogState>> = OnceLock::new();

pub fn get_log_state() -> Arc<LogState> {
    GLOBAL_LOG_STATE
        .get_or_init(|| {
            Arc::new(LogState {
                log_dir: OnceLock::new(),
                inner: Mutex::new(WriterInner {
                    current_date: None,
                    current_file: None,
                    startup_buffer: Vec::new(),
                }),
                easytier_inner: Mutex::new(WriterInner {
                    current_date: None,
                    current_file: None,
                    startup_buffer: Vec::new(),
                }),
                // 默认只记录 WARN 及以上：常规使用时日志文件不再被 INFO 噪音填满，
                // 需要排查时在调试页临时降到 INFO/DEBUG/TRACE。
                active_level: AtomicU8::new(log::LevelFilter::Warn as usize as u8),
            })
        })
        .clone()
}

/// 控制台与 WebView 目标只收 Warn 及以上。
///
/// 库（jni、reqwest、toasty 等）在 DEBUG/TRACE 下会持续输出：真机 logcat 会被刷到
/// 每秒上万行，而 WebView 目标每转发一条都要过一次 JNI，`jni` 又会为这次调用再记一条
/// 日志——放行它们会在几秒内把主线程压到 ANR。逐条的 DEBUG/TRACE 应用日志仍然写进
/// 日志文件（由用户的保留级别控制）。
///
/// EasyTier 的日志默认不进这两个实时目标，只写独立的日志文件，避免干扰软件本体的
/// 输出查看；需要实时观察时设 `SZU_LOG_EASYTIER_STDIO=1`。文件输出不受此开关影响。
pub fn quiet_targets(metadata: &log::Metadata) -> bool {
    if is_easytier_target(metadata) && !easytier_stdio_enabled() {
        return false;
    }
    metadata.level() <= log::Level::Warn && !retry_noise_muted(metadata)
}

/// 是否把 EasyTier 日志也输出到 Stdout/Webview。进程内只读环境变量一次。
fn easytier_stdio_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| easytier_stdio_from_env(std::env::var("SZU_LOG_EASYTIER_STDIO")))
}

fn easytier_stdio_from_env(value: Result<String, std::env::VarError>) -> bool {
    value.as_deref() == Ok("1")
}

/// 上游重试循环产生的固定噪声目标。
///
/// EasyTier 的 peer center 每 5–10 秒向「当前网络中 peer id 最小的成员」同步一次
/// 全局 peer 信息。对端掉线或被系统挂起（手机端最常见）后，上游既不退避也不降级，
/// 会在路由过期前把同一条 `get global info from center server ... Timeout` /
/// `report peers to center server ... Timeout` 刷满整段日志；本应用对这条重试没有
/// 任何可执行的处置（数据面照常按路由走中继）。因此默认保留级别（ERROR/WARN）下
/// 丢弃它，用户主动把级别调到 INFO/DEBUG/TRACE 排查组网时再完整记录。
const RETRY_NOISE_TARGETS: &[&str] = &["easytier_core::peers::peer_center::instance"];

fn is_retry_noise(metadata: &log::Metadata) -> bool {
    metadata.level() == log::Level::Error && RETRY_NOISE_TARGETS.contains(&metadata.target())
}

pub fn is_easytier_target(metadata: &log::Metadata) -> bool {
    metadata.target().starts_with("easytier")
}

fn retry_noise_muted(metadata: &log::Metadata) -> bool {
    if !is_retry_noise(metadata) {
        return false;
    }
    let active = get_log_state().active_level.load(Ordering::Relaxed);
    level_from_u8(active) <= log::LevelFilter::Warn
}

fn make_writer(
    kind: LogKind,
) -> (
    DailyLogWriter,
    impl Fn(&log::Metadata) -> bool + Send + Sync + 'static,
) {
    let state = get_log_state();
    let writer_state = state.clone();
    let filter_state = state.clone();

    let writer = DailyLogWriter {
        state: writer_state,
        kind,
    };
    let filter = move |metadata: &log::Metadata| {
        let max_val = filter_state.active_level.load(Ordering::Relaxed);
        let max_level = level_from_u8(max_val);
        let target_matches = match kind {
            LogKind::Main => !is_easytier_target(metadata),
            LogKind::Easytier => is_easytier_target(metadata),
        };
        target_matches && metadata.level() <= max_level && !retry_noise_muted(metadata)
    };

    (writer, filter)
}

pub fn create_daily_writer() -> (
    DailyLogWriter,
    impl Fn(&log::Metadata) -> bool + Send + Sync + 'static,
) {
    make_writer(LogKind::Main)
}

pub fn create_easytier_writer() -> (
    DailyLogWriter,
    impl Fn(&log::Metadata) -> bool + Send + Sync + 'static,
) {
    make_writer(LogKind::Easytier)
}

pub fn initialize(app: &AppHandle) {
    let state = get_log_state();

    if let Ok(dir) = crate::app_paths::log_dir(app) {
        let _ = fs::create_dir_all(&dir);
        let _ = state.log_dir.set(dir.clone());
        log::info!("日志目录: {}", dir.display());

        // Drain any startup buffer into today's log file
        drain_startup_buffer(&state, &dir, LogKind::Main);
        drain_startup_buffer(&state, &dir, LogKind::Easytier);

        let _ = auto_cleanup(&dir);
    }

    if let Some(level) = crate::preferences::load::<String>(crate::preferences::LOG_LEVEL)
        .ok()
        .flatten()
        .and_then(|level| parse_level(&level))
    {
        state
            .active_level
            .store(level as usize as u8, Ordering::Release);
    }
}

fn drain_startup_buffer(state: &LogState, dir: &Path, kind: LogKind) {
    if let Ok(mut inner) = state.inner_for(kind).lock() {
        let today = today_date_str();
        let file_path = dir.join(format!("{}_{}.log", kind.prefix(), today));
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file_path)
        {
            if !inner.startup_buffer.is_empty() {
                let _ = file.write_all(&inner.startup_buffer);
                inner.startup_buffer.clear();
            }
            inner.current_file = Some(file);
            inner.current_date = Some(today);
        }
    }
}

pub fn today_date_str() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn timestamp_now() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

fn level_from_u8(val: u8) -> log::LevelFilter {
    match val {
        1 => log::LevelFilter::Error,
        2 => log::LevelFilter::Warn,
        3 => log::LevelFilter::Info,
        4 => log::LevelFilter::Debug,
        5 => log::LevelFilter::Trace,
        _ => log::LevelFilter::Warn,
    }
}

pub fn parse_level(str_level: &str) -> Option<log::LevelFilter> {
    match str_level.to_uppercase().as_str() {
        "ERROR" => Some(log::LevelFilter::Error),
        "WARN" | "WARNING" => Some(log::LevelFilter::Warn),
        "INFO" => Some(log::LevelFilter::Info),
        "DEBUG" => Some(log::LevelFilter::Debug),
        "TRACE" => Some(log::LevelFilter::Trace),
        _ => None,
    }
}

pub fn level_to_str(filter: log::LevelFilter) -> &'static str {
    match filter {
        log::LevelFilter::Error => "ERROR",
        log::LevelFilter::Warn => "WARN",
        log::LevelFilter::Info => "INFO",
        log::LevelFilter::Debug => "DEBUG",
        log::LevelFilter::Trace => "TRACE",
        log::LevelFilter::Off => "OFF",
    }
}

pub fn set_log_level(level_str: &str) -> Result<String, String> {
    let state = get_log_state();
    let filter = parse_level(level_str)
        .ok_or_else(|| format!("无效的日志级别: {level_str}，支持 DEBUG, INFO, WARN, ERROR"))?;

    state
        .active_level
        .store(filter as usize as u8, Ordering::Release);

    let normalized = level_to_str(filter).to_string();
    if let Err(error) = crate::preferences::save(crate::preferences::LOG_LEVEL, &normalized) {
        log::warn!("保存日志级别失败，本次仅在本进程生效: {error}");
    }

    log::info!("日志文件保留级别已设置为: {}", normalized);
    Ok(normalized)
}

fn configured_log_dir(app: &AppHandle) -> Result<PathBuf, String> {
    if let Some(dir) = get_log_state().log_dir.get() {
        return Ok(dir.clone());
    }
    crate::app_paths::log_dir(app)
}

/// 打开日志目录内的文件。
///
/// Android 不走 tauri-plugin-opener：它的移动端实现把路径当裸字符串转发，与
/// Kotlin 侧 `OpenArgs` 的对象契约不符（Jackson 反序列化直接失败）；私有目录
/// 也拿不到带读取授权的 URI。桌面仍交给 opener。
pub fn open_log_file(app: &AppHandle, requested: &str) -> Result<(), String> {
    let log_dir = configured_log_dir(app)?;
    let log_dir = log_dir
        .canonicalize()
        .map_err(|_| "日志目录不可用".to_string())?;
    let path = Path::new(requested)
        .canonicalize()
        .map_err(|_| "日志文件不存在".to_string())?;
    if !path.starts_with(&log_dir) {
        return Err("只能打开日志目录内的文件".to_string());
    }

    #[cfg(target_os = "android")]
    {
        android::open_log_file(&path)
    }
    #[cfg(not(target_os = "android"))]
    {
        use tauri_plugin_opener::OpenerExt;

        app.opener()
            .open_path(path.to_string_lossy().into_owned(), None::<String>)
            .map_err(|error| error.to_string())
    }
}

pub fn get_log_info(app: &AppHandle) -> Result<LogInfo, String> {
    let state = get_log_state();
    let log_dir = configured_log_dir(app)?;

    let today = today_date_str();
    let today_log_path = log_dir.join(format!("{APP_LOG_PREFIX}_{today}.log"));
    let easytier_log_path = log_dir.join(format!("{EASYTIER_LOG_PREFIX}_{today}.log"));

    let mut total_size_bytes = 0u64;
    let mut files = Vec::new();

    if let Ok(entries) = fs::read_dir(&log_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                if let Some(ext) = path.extension() {
                    if ext == "log" {
                        let name = entry.file_name().to_string_lossy().to_string();
                        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                        let modified_ms = entry
                            .metadata()
                            .and_then(|m| m.modified())
                            .ok()
                            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);

                        total_size_bytes += size;
                        files.push(LogFileInfo {
                            name,
                            size_bytes: size,
                            modified_ms,
                        });
                    }
                }
            }
        }
    }

    // Sort files descending by modified time (newest first)
    files.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));

    let current_level =
        level_to_str(level_from_u8(state.active_level.load(Ordering::Acquire))).to_string();

    Ok(LogInfo {
        today_log_path: today_log_path.to_string_lossy().to_string(),
        easytier_log_path: easytier_log_path.to_string_lossy().to_string(),
        log_dir: log_dir.to_string_lossy().to_string(),
        total_size_bytes,
        file_count: files.len(),
        current_level,
        available_levels: vec![
            "DEBUG".to_string(),
            "INFO".to_string(),
            "WARN".to_string(),
            "ERROR".to_string(),
        ],
        files,
    })
}

pub fn clear_logs(app: &AppHandle) -> Result<LogInfo, String> {
    let state = get_log_state();
    let log_dir = configured_log_dir(app)?;

    if let Ok(mut inner) = state.inner.lock() {
        inner.current_file = None;
        inner.current_date = None;
        inner.startup_buffer.clear();
    }
    if let Ok(mut inner) = state.easytier_inner.lock() {
        inner.current_file = None;
        inner.current_date = None;
        inner.startup_buffer.clear();
    }

    if let Ok(entries) = fs::read_dir(&log_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                if let Some(ext) = path.extension() {
                    if ext == "log" || ext == "jsonl" || ext == "bak" {
                        let _ = fs::remove_file(path);
                    }
                }
            }
        }
    }

    log::info!("所有本地日志已清空");
    get_log_info(app)
}

pub fn auto_cleanup(log_dir: &Path) -> io::Result<()> {
    if !log_dir.exists() {
        return Ok(());
    }

    let today = Local::now().date_naive();
    let entries = fs::read_dir(log_dir)?;

    struct FileEntry {
        path: PathBuf,
        date: Option<NaiveDate>,
        modified: SystemTime,
        size: u64,
    }

    let mut log_files = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }

        let is_log = path.extension().is_some_and(|ext| ext == "log");
        if !is_log {
            continue;
        }

        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let metadata = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };

        // Parse date from file name: your-szu-life_YYYY-MM-DD.log
        let date = parse_date_from_file_name(file_name);
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let size = metadata.len();

        log_files.push(FileEntry {
            path,
            date,
            modified,
            size,
        });
    }

    // 1. Time-based retention: remove files older than 7 days
    log_files.retain(|file| {
        let is_expired = if let Some(file_date) = file.date {
            (today - file_date).num_days() >= MAX_RETENTION_DAYS
        } else if let Ok(elapsed) = SystemTime::now().duration_since(file.modified) {
            elapsed.as_secs() >= (MAX_RETENTION_DAYS as u64) * 86400
        } else {
            false
        };

        if is_expired {
            let _ = fs::remove_file(&file.path);
            false
        } else {
            true
        }
    });

    // 2. Size-based retention: if total size >= 10MB, delete oldest files until under 10MB
    let total_size: u64 = log_files.iter().map(|f| f.size).sum();
    if total_size >= MAX_LOG_SIZE_BYTES {
        // Sort oldest first: by date if both have it, otherwise by modified time
        log_files.sort_by(|a, b| match (a.date, b.date) {
            (Some(da), Some(db)) => da.cmp(&db),
            _ => a.modified.cmp(&b.modified),
        });

        let mut current_total = total_size;
        for file in log_files {
            if current_total < MAX_LOG_SIZE_BYTES {
                break;
            }
            if fs::remove_file(&file.path).is_ok() {
                current_total = current_total.saturating_sub(file.size);
            }
        }
    }

    Ok(())
}

fn parse_date_from_file_name(file_name: &str) -> Option<NaiveDate> {
    let name_without_ext = file_name.strip_suffix(".log")?;
    // 两种前缀（your-szu-life / your-szu-life-easytier）都以 `_YYYY-MM-DD` 结尾，
    // 取最后一个下划线之后的日期段即可。
    let date_part = name_without_ext
        .rsplit_once('_')
        .map(|(_, date)| date)
        .unwrap_or(name_without_ext);

    // Matches YYYY-MM-DD
    if date_part.len() == 10 {
        NaiveDate::parse_from_str(date_part, "%Y-%m-%d").ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_date_from_file_names() {
        assert_eq!(
            parse_date_from_file_name("your-szu-life_2026-10-25.log"),
            Some(NaiveDate::from_ymd_opt(2026, 10, 25).unwrap())
        );
        assert_eq!(
            parse_date_from_file_name("your-szu-life-easytier_2026-10-25.log"),
            Some(NaiveDate::from_ymd_opt(2026, 10, 25).unwrap())
        );
        assert_eq!(
            parse_date_from_file_name("2026-10-25.log"),
            Some(NaiveDate::from_ymd_opt(2026, 10, 25).unwrap())
        );
        assert_eq!(parse_date_from_file_name("invalid.log"), None);
    }

    fn metadata<'a>(level: log::Level, target: &'a str) -> log::Metadata<'a> {
        log::MetadataBuilder::new()
            .level(level)
            .target(target)
            .build()
    }

    /// 默认保留级别下屏蔽 EasyTier peer center 的重试 ERROR；用户主动降级到
    /// INFO/DEBUG/TRACE 排查组网时必须重新放行，其它目标/级别不受影响。
    #[test]
    fn retry_noise_only_muted_at_default_levels() {
        let state = get_log_state();
        let previous = state.active_level.load(Ordering::Relaxed);

        let center = metadata(
            log::Level::Error,
            "easytier_core::peers::peer_center::instance",
        );
        let other = metadata(log::Level::Error, "easytier_core::peers::peer_manager");
        let center_warn = metadata(
            log::Level::Warn,
            "easytier_core::peers::peer_center::instance",
        );

        state
            .active_level
            .store(log::LevelFilter::Warn as usize as u8, Ordering::Relaxed);
        assert!(retry_noise_muted(&center));
        assert!(!retry_noise_muted(&other), "其它目标的重试日志不能被吞掉");
        assert!(!retry_noise_muted(&center_warn), "只屏蔽 ERROR 级别");

        state
            .active_level
            .store(log::LevelFilter::Debug as usize as u8, Ordering::Relaxed);
        assert!(!retry_noise_muted(&center), "调试级别下必须完整记录");

        state.active_level.store(previous, Ordering::Relaxed);
    }

    #[test]
    fn auto_cleanup_deletes_old_files() {
        let dir = tempdir().unwrap();
        let log_dir = dir.path();

        let old_date = Local::now().date_naive() - chrono::Duration::days(8);
        let old_file = log_dir.join(format!(
            "{APP_LOG_PREFIX}_{}.log",
            old_date.format("%Y-%m-%d")
        ));
        let today = Local::now().date_naive();
        let today_file = log_dir.join(format!("{APP_LOG_PREFIX}_{}.log", today.format("%Y-%m-%d")));

        fs::write(&old_file, "old log content").unwrap();
        fs::write(&today_file, "today log content").unwrap();

        assert!(old_file.exists());
        assert!(today_file.exists());

        auto_cleanup(log_dir).unwrap();

        assert!(!old_file.exists(), "Files >= 7 days should be deleted");
        assert!(today_file.exists(), "Today's file should be retained");
    }

    #[test]
    fn auto_cleanup_deletes_excess_size_oldest_first() {
        let dir = tempdir().unwrap();
        let log_dir = dir.path();

        let date1 = Local::now().date_naive() - chrono::Duration::days(3);
        let date2 = Local::now().date_naive() - chrono::Duration::days(1);
        let date3 = Local::now().date_naive();

        let file1 = log_dir.join(format!("{APP_LOG_PREFIX}_{}.log", date1.format("%Y-%m-%d")));
        let file2 = log_dir.join(format!("{APP_LOG_PREFIX}_{}.log", date2.format("%Y-%m-%d")));
        let file3 = log_dir.join(format!("{APP_LOG_PREFIX}_{}.log", date3.format("%Y-%m-%d")));

        // Create 3 files: 6MB, 4MB, 4MB (total 14MB > 10MB limit)
        // Deleting file1 (6MB) leaves 8MB (< 10MB limit), so file2 and file3 are kept.
        let chunk6 = vec![b'x'; 6 * 1024 * 1024];
        let chunk4 = vec![b'x'; 4 * 1024 * 1024];
        fs::write(&file1, &chunk6).unwrap();
        fs::write(&file2, &chunk4).unwrap();
        fs::write(&file3, &chunk4).unwrap();

        auto_cleanup(log_dir).unwrap();

        // Oldest file should be removed first to get under 10MB
        assert!(!file1.exists(), "Oldest file should be deleted");
        assert!(file2.exists());
        assert!(file3.exists());
    }

    #[test]
    fn default_level_is_warn() {
        let state = get_log_state();
        assert_eq!(
            level_from_u8(state.active_level.load(Ordering::Acquire)),
            log::LevelFilter::Warn
        );
    }

    #[test]
    fn quiet_targets_only_let_warn_and_above_through() {
        let info = log::Metadata::builder()
            .level(log::Level::Info)
            .target("your_szu_life::mesh")
            .build();
        let warn = log::Metadata::builder()
            .level(log::Level::Warn)
            .target("your_szu_life::mesh")
            .build();
        assert!(!quiet_targets(&info));
        assert!(quiet_targets(&warn));
    }

    #[test]
    fn easytier_stdio_env_only_enables_on_one() {
        assert!(easytier_stdio_from_env(Ok("1".to_string())));
        assert!(!easytier_stdio_from_env(Ok("0".to_string())));
        assert!(!easytier_stdio_from_env(Ok("true".to_string())));
        assert!(!easytier_stdio_from_env(Err(
            std::env::VarError::NotPresent
        )));
    }

    /// EasyTier 日志默认不进实时目标（Stdout/Webview），只写文件；这段判断不受
    /// `SZU_LOG_EASYTIER_STDIO` 之外的影响，用全局状态默认值验证即可。
    #[test]
    fn quiet_targets_excludes_easytier_by_default() {
        let warn = log::Metadata::builder()
            .level(log::Level::Warn)
            .target("easytier_core::peer_manager")
            .build();
        // 该测试默认不设环境变量，因此 EasyTier 日志应被实时目标过滤掉；
        // 文件过滤器仍会保留（见 file_filters_split_easytier_from_app_logs）。
        assert!(!quiet_targets(&warn));
    }

    /// 主文件与 EasyTier 文件的过滤器对同一条记录必须互斥：EasyTier target 只进
    /// EasyTier 文件，应用 target 只进主文件，两个文件合起来不丢记录。
    #[test]
    fn file_filters_split_easytier_from_app_logs() {
        let (_, main_filter) = create_daily_writer();
        let (_, easytier_filter) = create_easytier_writer();

        // 用 Warn 级别：默认保留级别（Warn）下一定放行，不需要改动全局 active_level。
        let app = metadata(log::Level::Warn, "your_szu_life::mesh");
        let easytier = metadata(log::Level::Warn, "easytier_core::peer_manager");

        assert!(main_filter(&app));
        assert!(!easytier_filter(&app));
        assert!(!main_filter(&easytier));
        assert!(easytier_filter(&easytier));
    }

    #[test]
    fn warn_survives_the_level_round_trip() {
        let filter = parse_level("WARN").expect("WARN 是合法级别");
        assert_eq!(level_to_str(filter), "WARN");
        assert_eq!(level_from_u8(filter as usize as u8), log::LevelFilter::Warn);
    }
}
