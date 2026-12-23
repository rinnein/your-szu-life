//! MCP 图片句柄注册表：把试卷/题库中的图片引用登记为本地回环代理 URL，
//! 避免把 base64 塞进工具返回，也避免把任意 URL 直接暴露给外部调用方。

use base64::Engine;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_ENTRIES: usize = 512;
const TTL: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug)]
struct Entry {
    source: String,
    created_at: Instant,
}

#[derive(Default)]
struct Registry {
    entries: HashMap<String, Entry>,
    by_source: HashMap<String, String>,
}

static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();

fn registry() -> &'static Mutex<Registry> {
    REGISTRY.get_or_init(|| Mutex::new(Registry::default()))
}

fn random_token() -> String {
    use rand::Rng;
    let mut bytes = [0u8; 24];
    rand::rng().fill_bytes(&mut bytes);
    szu_core::hex::encode(&bytes)
}

fn evict_expired(reg: &mut Registry) {
    let now = Instant::now();
    let expired: Vec<String> = reg
        .entries
        .iter()
        .filter(|(_, e)| now.duration_since(e.created_at) >= TTL)
        .map(|(k, _)| k.clone())
        .collect();
    for token in expired {
        if let Some(entry) = reg.entries.remove(&token) {
            if reg.by_source.get(&entry.source).is_some_and(|t| t == &token) {
                reg.by_source.remove(&entry.source);
            }
        }
    }
    while reg.entries.len() > MAX_ENTRIES {
        let oldest = reg
            .entries
            .iter()
            .min_by_key(|(_, e)| e.created_at)
            .map(|(k, _)| k.clone());
        match oldest {
            Some(token) => {
                if let Some(entry) = reg.entries.remove(&token) {
                    if reg.by_source.get(&entry.source).is_some_and(|t| t == &token) {
                        reg.by_source.remove(&entry.source);
                    }
                }
            }
            None => break,
        }
    }
}

/// 登记一个图片引用，返回仅供 `/image/{token}` 使用的不透明令牌。
pub fn register(source: String) -> String {
    let mut reg = registry().lock().unwrap();
    evict_expired(&mut reg);
    if let Some(token) = reg.by_source.get(&source) {
        return token.clone();
    }
    let token = random_token();
    reg.by_source.insert(source.clone(), token.clone());
    reg.entries.insert(
        token.clone(),
        Entry {
            source,
            created_at: Instant::now(),
        },
    );
    token
}

pub fn lookup(token: &str) -> Option<String> {
    let mut reg = registry().lock().unwrap();
    evict_expired(&mut reg);
    reg.entries.get(token).map(|e| e.source.clone())
}

/// 解析登记的图片引用为 `(原始字节, MIME)`；仅允许 PNG/JPEG/WebP/GIF 且 ≤ 1 MiB。
pub async fn resolve_bytes(
    app: &tauri::AppHandle,
    source: &str,
) -> Result<(Vec<u8>, &'static str), ImageError> {
    const MAX_IMAGE_BYTES: usize = 1024 * 1024;
    let uri = if let Ok(service) = szu_uooc::uooc::service(app) {
        let resolved = service.resolve_image_reference(source).await;
        if resolved.is_empty() {
            return Err(ImageError::NotFound);
        }
        resolved
    } else {
        return Err(ImageError::Unavailable);
    };
    let (header, data) = uri
        .strip_prefix("data:image/")
        .and_then(|s| s.split_once(";base64,"))
        .ok_or(ImageError::Unsupported)?;
    let mime = match header.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpeg" | "jpg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return Err(ImageError::Unsupported),
    };
    if data.len() > (MAX_IMAGE_BYTES * 4 / 3) + 4 {
        return Err(ImageError::TooLarge);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| ImageError::Unsupported)?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(ImageError::TooLarge);
    }
    Ok((bytes, mime))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageError {
    NotFound,
    Unsupported,
    TooLarge,
    Unavailable,
}

impl ImageError {
    pub fn status(self) -> axum::http::StatusCode {
        match self {
            ImageError::NotFound => axum::http::StatusCode::NOT_FOUND,
            ImageError::Unsupported => axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ImageError::TooLarge => axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            ImageError::Unavailable => axum::http::StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

/// 将 MCP 服务当前 HTTP 端口注入全局状态，供工具把图片引用改写为代理 URL。
static HTTP_BASE: OnceLock<Mutex<Option<String>>> = OnceLock::new();

pub fn set_http_base(port: u16) {
    let base = format!("http://127.0.0.1:{port}/image");
    *HTTP_BASE.get_or_init(|| Mutex::new(None)).lock().unwrap() = Some(base);
}

pub fn clear_http_base() {
    if let Some(lock) = HTTP_BASE.get() {
        *lock.lock().unwrap() = None;
    }
}

pub fn http_base() -> Option<String> {
    HTTP_BASE.get()?.lock().unwrap().clone()
}

pub fn proxy_url(source: &str) -> String {
    if let Some(base) = http_base() {
        let token = register(source.to_string());
        format!("{base}/{token}")
    } else {
        source.to_string()
    }
}

/// 将 Markdown 图片语法中的来源改写为代理 URL，保留 alt 与其余文本。
pub fn rewrite_markdown_images(text: &str) -> String {
    let images = szu_uooc::uooc::quiz::richtext::find_markdown_images(text);
    if images.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + images.len() * 64);
    let mut cursor = 0;
    for image in images {
        if image.start < cursor || image.end > text.len() {
            continue;
        }
        out.push_str(&text[cursor..image.start]);
        let alt = szu_uooc::uooc::quiz::richtext::markdown_image(&image.alt, &proxy_url(&image.src));
        out.push_str(&alt);
        cursor = image.end;
    }
    out.push_str(&text[cursor..]);
    out
}
