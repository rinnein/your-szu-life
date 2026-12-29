use super::model::{Answers, Kind, OptionItem, Question, Review};
use super::richtext::{
    clean_rich_text, prepare_rich_text_for_upload, strip_markdown_images, BankImage,
    UploadContext, UploadImage,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::Duration;

static HTML_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<(?:[a-zA-Z/][a-zA-Z0-9:-]*\b[^>]*|!--[\s\S]*?--)>").unwrap()
});

/// 去除字符串中的所有 HTML 标签并解析常见实体字符，保证输出纯文本
pub fn strip_html_tags(raw: &str) -> String {
    let stripped = HTML_TAG_RE.replace_all(raw, " ");
    let unescaped = stripped
        .replace("&nbsp;", " ")
        .replace("&ensp;", " ")
        .replace("&emsp;", " ")
        .replace("&thinsp;", " ")
        .replace("&#160;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'");
    unescaped.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub const EMBEDDING_DIMENSIONS: usize = 512;

fn deserialize_flex_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct FlexStringVisitor;
    impl<'de> serde::de::Visitor<'de> for FlexStringVisitor {
        type Value = String;
        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("a string, number, or boolean")
        }
        fn visit_str<E>(self, v: &str) -> Result<String, E> {
            Ok(v.to_string())
        }
        fn visit_string<E>(self, v: String) -> Result<String, E> {
            Ok(v)
        }
        fn visit_i64<E>(self, v: i64) -> Result<String, E> {
            Ok(v.to_string())
        }
        fn visit_u64<E>(self, v: u64) -> Result<String, E> {
            Ok(v.to_string())
        }
        fn visit_f64<E>(self, v: f64) -> Result<String, E> {
            Ok(v.to_string())
        }
        fn visit_bool<E>(self, v: bool) -> Result<String, E> {
            Ok(v.to_string())
        }
    }
    deserializer.deserialize_any(FlexStringVisitor)
}

fn deserialize_opt_flex_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(val.map(|v| match v {
        serde_json::Value::String(s) => s,
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }))
}

fn deserialize_flex_values<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw_list = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let string_list = raw_list
        .into_iter()
        .map(|v| match v {
            serde_json::Value::String(s) => s,
            serde_json::Value::Bool(b) => {
                if b {
                    "A".to_string()
                } else {
                    "B".to_string()
                }
            }
            serde_json::Value::Number(n) => n.to_string(),
            other => other.to_string(),
        })
        .collect();
    Ok(string_list)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct QaOption {
    #[serde(default, deserialize_with = "deserialize_flex_string")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_flex_string")]
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct QaAnswer {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_flex_values")]
    pub values: Vec<String>,
    #[serde(default, rename = "isCorrect")]
    pub is_correct: bool,
    #[serde(default)]
    pub confidence: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct QaImage {
    #[serde(rename = "pic_id")]
    pub pic_id: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct QaQuestion {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub tid: Option<String>,
    #[serde(default, rename = "questionId", deserialize_with = "deserialize_opt_flex_string")]
    pub question_id: Option<String>,
    #[serde(default, rename = "type")]
    pub question_type: Option<String>,
    #[serde(default)]
    pub stem: Option<String>,
    #[serde(default, rename = "stemHash")]
    pub stem_hash: Option<String>,
    #[serde(default)]
    pub options: Option<Vec<QaOption>>,
    #[serde(default)]
    pub answers: Vec<QaAnswer>,
    #[serde(default)]
    pub images: Vec<QaImage>,
    #[serde(default, rename = "stemEmbedding")]
    pub stem_embedding: Option<Vec<f32>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct QaTaskGroup {
    pub tid: String,
    #[serde(default)]
    pub cid: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct QaTaskResponse {
    #[serde(default, rename = "taskGroup")]
    pub task_group: Option<QaTaskGroup>,
    #[serde(default)]
    pub questions: Vec<QaQuestion>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QaUploadOption {
    pub id: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct QaUploadQuestion {
    pub question_id: String,
    #[serde(rename = "type")]
    pub question_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<QaUploadOption>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blanks: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correct_answers: Option<Vec<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrong_answers: Option<Vec<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embedding: Option<Vec<f32>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct QaBatchUploadPayload {
    pub tid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub course_name: Option<String>,
    pub questions: Vec<QaUploadQuestion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<UploadImage>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct QaBatchUploadResponse {
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
    /// 服务端会返回剥离图片后的正式题目文本（`#<pic_id>`）与图片库映射。
    #[serde(default)]
    pub questions: Vec<QaQuestion>,
    #[serde(default)]
    pub images: Vec<QaImage>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalBankAnswer {
    #[serde(default)]
    pub id: Option<i64>,
    pub values: Vec<serde_json::Value>,
    #[serde(rename = "isCorrect")]
    pub is_correct: bool,
    #[serde(default = "default_answer_source")]
    pub source: String,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
}

fn default_answer_source() -> String {
    "local".into()
}

fn default_confidence() -> f64 {
    1.0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalBankQuestion {
    pub cid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub course_name: Option<String>,
    pub tid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_name: Option<String>,
    pub question_id: String,
    #[serde(rename = "type")]
    pub question_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<QaUploadOption>>,
    #[serde(default)]
    pub blanks: usize,
    #[serde(default)]
    pub answers: Vec<LocalBankAnswer>,
    #[serde(default)]
    pub correct_answers: Vec<String>,
    /// 题目图片缓存：未上传时 `temp_pic_id → URL`，上传成功后 `pic_id → URL`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<BankImage>,
    pub uploaded: bool,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct BankMatchItem {
    pub tid: String,
    pub question_id: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExamViewDetails {
    pub questions: Vec<Question>,
    pub answers: Answers,
    pub reviews: Vec<Review>,
    pub student_answers: Answers,
    pub wrong_answers: Answers,
    pub total_score: Option<f64>,
    pub grade_score: Option<f64>,
    pub task_title: Option<String>,
    /// 官网逐题判分结果（仅用于已提交试卷的对/错展示，不参与题库构建）。
    #[serde(default)]
    pub question_results: BTreeMap<String, QuestionOutcome>,
}

/// 单题判分展示数据。`correct` 表示是否拿到满分；部分得分时 `earned < total`。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QuestionOutcome {
    pub correct: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earned: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<f64>,
}

/// 试卷最后一次作答提交快照
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmittedPaperRecord {
    pub cid: String,
    pub tid: String,
    pub task_title: Option<String>,
    pub questions: Vec<Question>,
    pub answers: Answers,
    pub submitted_at_ms: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct BankMatchPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<BankMatchItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_question_ids: Option<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingOnServerItem {
    pub tid: Option<String>,
    #[serde(alias = "question_id")]
    pub question_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankMatchResponse {
    #[serde(default, alias = "missing_on_server")]
    pub missing_on_server: Vec<MissingOnServerItem>,
}

/// 已结课/复习模式之外的课程是否需要向共享题库贡献数据。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CourseShareNeed {
    /// 服务端完全没有收录该 cid，需要从官方接口构建整门课程题库并上传。
    EntireCourse,
    /// 服务端已有该课程，但这些题组里存在缺少正确答案、需要补传的题目。
    TaskGroups(Vec<String>),
    /// 服务端已有该课程，且没有待补答案的题目。
    Satisfied,
}

/// 按 cid 询问共享题库：课程不存在，或存在但仍有 `answer_request` 任务时，才需要本地构建。
pub async fn course_share_need(
    server_url: &str,
    api_key: Option<&str>,
    cid: &str,
) -> Result<CourseShareNeed, String> {
    let api_base = resolve_api_base(server_url);
    let client = http_client()?;

    let course_url = format!("{api_base}/courses/{cid}");
    let mut req = client.get(&course_url);
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            req = req.header("x-api-key", trimmed);
        }
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("查询题库课程失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("查询题库课程失败，状态码: {}", resp.status()));
    }
    let data: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析题库课程响应失败: {e}"))?;
    let course_exists = data
        .get("course")
        .is_some_and(|course| !course.is_null());
    if !course_exists {
        return Ok(CourseShareNeed::EntireCourse);
    }

    let tasks_url = format!("{api_base}/automation/tasks?cid={cid}&type=answer_request&limit=100");
    let mut req = client.get(&tasks_url);
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            req = req.header("x-api-key", trimmed);
        }
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("查询题库待补答案任务失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "查询题库待补答案任务失败，状态码: {}",
            resp.status()
        ));
    }
    let data: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析题库待补答案任务失败: {e}"))?;
    let mut tids = Vec::new();
    if let Some(tasks) = data.get("tasks").and_then(|tasks| tasks.as_array()) {
        for task in tasks {
            if task.get("taskType").and_then(|t| t.as_str()) != Some("answer_request") {
                continue;
            }
            if task
                .get("cid")
                .and_then(|c| c.as_str())
                .is_some_and(|task_cid| task_cid != cid)
            {
                continue;
            }
            if let Some(tid) = task.get("tid").and_then(|t| t.as_str()) {
                if !tid.trim().is_empty() && !tids.iter().any(|existing| existing == tid) {
                    tids.push(tid.to_string());
                }
            }
        }
    }
    if tids.is_empty() {
        Ok(CourseShareNeed::Satisfied)
    } else {
        Ok(CourseShareNeed::TaskGroups(tids))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingModelStatus {
    pub status: String,
    pub cached_count: usize,
    pub total_dimension: usize,
    pub updated_at_ms: i64,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaSearchResultItem {
    pub question_id: String,
    pub tid: Option<String>,
    pub cid: Option<String>,
    pub stem: String,
    pub question_type: String,
    pub similarity: f64,
    pub answers: Vec<String>,
    pub source: String,
    #[serde(default)]
    pub options: Option<Vec<QaUploadOption>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<QaImage>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaAccountStatus {
    pub api_key: Option<String>,
    pub is_anonymous: bool,
    pub user_id: Option<String>,
    pub user_name: Option<String>,
    pub permission_level: String,
    pub can_overwrite: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaDeviceCodeResponse {
    #[serde(alias = "device_code")]
    pub device_code: String,
    #[serde(alias = "user_code")]
    pub user_code: String,
    #[serde(alias = "verification_uri")]
    pub verification_uri: String,
    #[serde(alias = "verification_uri_complete")]
    pub verification_uri_complete: String,
    #[serde(alias = "expires_in")]
    pub expires_in: u64,
    #[serde(alias = "interval")]
    pub interval: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaDeviceTokenPollResult {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QaHttpRequest {
    pub url: String,
    pub method: String,
    #[serde(default)]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub body: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QaHttpResponse {
    pub status: u16,
    pub status_text: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

/// 题库相关的出网客户端。
///
/// 题库服务器地址由用户填写，本地/内网/校内网是否绕过代理统一由 netproxy
/// 按请求目标判断，这里不需要（也不应该）自己区分。
pub fn http_client() -> Result<reqwest::Client, String> {
    #[cfg(target_os = "android")]
    szu_core::platform_tls::initialize_platform_verifier()?;
    szu_core::netproxy::client_builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("无法构建 HTTP 客户端: {e}"))
}

/// Fetch one QA-server image by `pic_id` and return it as a `data:<mime>;base64,...` URI.
///
/// Used only at the AI boundary: the model contract requires real image bytes, so a
/// `#<pic_id>` reference that the local bank cannot resolve is materialised here.
/// Anything unexpected (non-2xx, non-image bytes, oversized body, transport error)
/// degrades to `Ok(None)` with a warning — it must never abort the whole AI batch.
pub async fn fetch_qa_image_as_data_uri(
    server_url: &str,
    api_key: Option<&str>,
    pic_id: &str,
) -> Result<Option<String>, String> {
    const MAX_IMAGE_BYTES: usize = 1024 * 1024;

    // `pic_id` arrives from a `#<...>` markdown reference in a user-supplied
    // question stem. Never allow it to alter the request path or query: a value
    // like `../auth/device/code` must not turn an image GET into an unrelated
    // endpoint call. Strict allowlist: ASCII alphanumeric, '-', '_' and single
    // '.', with `..` explicitly rejected.
    if pic_id.is_empty()
        || pic_id == "."
        || pic_id == ".."
        || pic_id.contains("..")
        || !pic_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        log::warn!("题库图片 ID 非法，已忽略: {pic_id:?}");
        return Ok(None);
    }

    let client = http_client()?;
    let url = format!("{}/images/{}", resolve_api_base(server_url), pic_id);
    let mut req = client.get(&url);
    if let Some(key) = api_key.filter(|key| !key.trim().is_empty()) {
        req = req.header("x-api-key", key.trim());
    }

    let mut response = match req.send().await {
        Ok(response) => response,
        Err(error) => {
            log::warn!("拉取题库图片失败（网络错误）: {url} ({error})");
            return Ok(None);
        }
    };
    if !response.status().is_success() {
        log::warn!("拉取题库图片失败（HTTP {}）: {url}", response.status());
        return Ok(None);
    }

    // Stream in bounded chunks instead of buffering the whole body with
    // `response.bytes()`: a hostile/huge response must never allocate more than
    // the 1 MiB limit before we decide to drop it. Mirrors `Client::quiz_image`.
    let mut bytes = Vec::new();
    loop {
        let chunk = match response.chunk().await {
            Ok(chunk) => chunk,
            Err(error) => {
                log::warn!("读取题库图片失败: {url} ({error})");
                return Ok(None);
            }
        };
        let Some(chunk) = chunk else { break };
        if bytes.len().saturating_add(chunk.len()) > MAX_IMAGE_BYTES {
            log::warn!("题库图片超过 {MAX_IMAGE_BYTES} 字节，已忽略: {url}");
            return Ok(None);
        }
        bytes.extend_from_slice(&chunk);
    }
    let format = match image::guess_format(&bytes) {
        Ok(format) => format,
        Err(error) => {
            log::warn!("题库图片格式无法识别，已忽略: {url} ({error})");
            return Ok(None);
        }
    };
    if !matches!(
        format,
        image::ImageFormat::Png
            | image::ImageFormat::Jpeg
            | image::ImageFormat::WebP
            | image::ImageFormat::Gif
    ) {
        log::warn!("题库图片格式不受支持，已忽略: {url} ({format:?})");
        return Ok(None);
    }

    use base64::Engine;
    Ok(Some(format!(
        "data:{};base64,{}",
        format.to_mime_type(),
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )))
}

pub async fn execute_qa_http_request(
    request: QaHttpRequest,
) -> Result<QaHttpResponse, String> {
    let client = http_client()?;
    let method = match request.method.to_uppercase().as_str() {
        "POST" => reqwest::Method::POST,
        "PUT" => reqwest::Method::PUT,
        "DELETE" => reqwest::Method::DELETE,
        "PATCH" => reqwest::Method::PATCH,
        "HEAD" => reqwest::Method::HEAD,
        _ => reqwest::Method::GET,
    };

    let mut req = client.request(method, &request.url);
    if let Some(headers) = request.headers {
        for (k, v) in headers {
            if let (Ok(name), Ok(val)) = (
                reqwest::header::HeaderName::from_bytes(k.as_bytes()),
                reqwest::header::HeaderValue::from_str(&v),
            ) {
                req = req.header(name, val);
            }
        }
    }

    if let Some(body) = request.body {
        req = req.body(body);
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("题库网络请求失败 ({}): {e}", request.url))?;

    let status = resp.status().as_u16();
    let status_text = resp.status().canonical_reason().unwrap_or("").to_string();
    let mut resp_headers = BTreeMap::new();
    for (k, v) in resp.headers() {
        if let Ok(v_str) = v.to_str() {
            resp_headers.insert(k.as_str().to_string(), v_str.to_string());
        }
    }
    let body = resp.text().await.unwrap_or_default();

    Ok(QaHttpResponse {
        status,
        status_text,
        headers: resp_headers,
        body,
    })
}

pub async fn get_qa_account_status(
    server_url: &str,
    api_key: Option<&str>,
) -> Result<QaAccountStatus, String> {
    let Some(key) = api_key.filter(|k| !k.trim().is_empty()) else {
        return Ok(QaAccountStatus {
            api_key: None,
            is_anonymous: true,
            user_id: None,
            user_name: None,
            permission_level: "unregistered".into(),
            can_overwrite: false,
        });
    };

    let base = server_url.trim_end_matches('/');
    let url = format!("{base}/api/automation/tasks?limit=1");
    let client = http_client()?;
    let resp = client.get(&url).header("x-api-key", key.trim()).send().await;

    match resp {
        Ok(res) if res.status().is_success() => {
            let data: serde_json::Value = res.json().await.unwrap_or_default();
            let account = &data["account"];
            let level = account["permissionLevel"].as_str().unwrap_or("anonymous");
            let is_anon = account["isAnonymous"].as_bool().unwrap_or(true);
            let can_overwrite = level == "authenticated" || level == "admin";

            Ok(QaAccountStatus {
                api_key: Some(key.to_string()),
                is_anonymous: is_anon,
                user_id: account["userId"].as_str().map(str::to_string),
                user_name: account["userName"].as_str().map(str::to_string),
                permission_level: level.to_string(),
                can_overwrite,
            })
        }
        _ => Ok(QaAccountStatus {
            api_key: Some(key.to_string()),
            is_anonymous: true,
            user_id: None,
            user_name: None,
            permission_level: "unknown".into(),
            can_overwrite: false,
        }),
    }
}

pub fn resolve_auth_base(server_url: &str) -> String {
    let base = server_url.trim().trim_end_matches('/');
    if base.ends_with("/api/auth") {
        base.to_string()
    } else if base.ends_with("/api") {
        format!("{base}/auth")
    } else {
        format!("{base}/api/auth")
    }
}

pub fn resolve_api_base(server_url: &str) -> String {
    let base = server_url.trim().trim_end_matches('/');
    if base.ends_with("/api/auth") {
        base.trim_end_matches("/auth").to_string()
    } else if base.ends_with("/api") {
        base.to_string()
    } else {
        format!("{base}/api")
    }
}

pub async fn request_device_code(server_url: &str) -> Result<QaDeviceCodeResponse, String> {
    let auth_base = resolve_auth_base(server_url);
    let url = format!("{auth_base}/device/code");
    let client = http_client()?;
    let payload = serde_json::json!({
        "client_id": "your-szu-life",
        "scope": "read write",
    });
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("请求设备码失败（无法连接到服务 {url}）: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        let err_text = resp.text().await.unwrap_or_default();
        let detail = if err_text.trim().is_empty() {
            format!("HTTP {status}")
        } else if let Ok(json) = serde_json::from_str::<serde_json::Value>(&err_text) {
            let desc = json["error_description"]
                .as_str()
                .or_else(|| json["message"].as_str())
                .or_else(|| json["error"].as_str())
                .unwrap_or(&err_text);
            format!("HTTP {status}: {desc}")
        } else {
            format!("HTTP {status}: {err_text}")
        };
        return Err(format!("申请设备码服务端返回错误 ({detail})，请求地址: {url}"));
    }

    let mut code_resp = resp
        .json::<QaDeviceCodeResponse>()
        .await
        .map_err(|e| format!("解析设备码响应失败: {e}"))?;

    let root_origin = {
        if let Ok(parsed) = reqwest::Url::parse(server_url) {
            let port_part = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
            format!("{}://{}{port_part}", parsed.scheme(), parsed.host_str().unwrap_or("localhost"))
        } else {
            server_url.trim().trim_end_matches('/').to_string()
        }
    };

    if code_resp.verification_uri.starts_with('/') {
        code_resp.verification_uri = format!("{root_origin}{}", code_resp.verification_uri);
    }
    if code_resp.verification_uri_complete.starts_with('/') {
        code_resp.verification_uri_complete = format!("{root_origin}{}", code_resp.verification_uri_complete);
    }

    Ok(code_resp)
}

pub async fn poll_device_token(
    server_url: &str,
    device_code: &str,
) -> Result<QaDeviceTokenPollResult, String> {
    let auth_base = resolve_auth_base(server_url);
    let token_url = format!("{auth_base}/device/token");
    let client = http_client()?;
    let payload = serde_json::json!({
        "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
        "device_code": device_code,
        "client_id": "your-szu-life",
    });
    let resp = client
        .post(&token_url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("轮询设备授权状态失败: {e}"))?;

    let status = resp.status();
    if status == reqwest::StatusCode::BAD_REQUEST {
        let body: serde_json::Value = resp.json().await.unwrap_or_default();
        let error_code = body["error"].as_str().unwrap_or("unknown_error");
        if error_code == "authorization_pending" || error_code == "slow_down" {
            return Ok(QaDeviceTokenPollResult {
                status: "pending".into(),
                api_key: None,
                error: None,
            });
        }
        let desc = body["error_description"].as_str().unwrap_or(error_code);
        return Ok(QaDeviceTokenPollResult {
            status: "error".into(),
            api_key: None,
            error: Some(format!("授权未完成或已失效: {desc}")),
        });
    }

    if !status.is_success() {
        let err_text = resp.text().await.unwrap_or_default();
        return Ok(QaDeviceTokenPollResult {
            status: "error".into(),
            api_key: None,
            error: Some(format!("轮询返回异常状态 HTTP {status}: {err_text}")),
        });
    }

    let token_data: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析 Token 响应失败: {e}"))?;

    if let Some(error_code) = token_data["error"].as_str() {
        if error_code == "authorization_pending" || error_code == "slow_down" {
            return Ok(QaDeviceTokenPollResult {
                status: "pending".into(),
                api_key: None,
                error: None,
            });
        }
        let desc = token_data["error_description"].as_str().unwrap_or(error_code);
        return Ok(QaDeviceTokenPollResult {
            status: "error".into(),
            api_key: None,
            error: Some(format!("授权失败: {desc}")),
        });
    }

    let access_token = token_data["access_token"]
        .as_str()
        .ok_or_else(|| "响应中缺少 access_token".to_string())?;

    // Request API Key creation with the access_token
    let api_key_url = format!("{auth_base}/api-key/create");
    let create_payload = serde_json::json!({
        "name": "your-szu-life",
        "prefix": "uooc_",
        "expiresIn": 31536000,
    });

    let key_resp = client
        .post(&api_key_url)
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {access_token}"))
        .json(&create_payload)
        .send()
        .await
        .map_err(|e| format!("获取 API Key 失败: {e}"))?;

    let key_status = key_resp.status();
    if !key_status.is_success() {
        let err_text = key_resp.text().await.unwrap_or_default();
        return Err(format!("通过设备凭据创建 API Key 失败 (HTTP {key_status}): {err_text}"));
    }

    let key_data: serde_json::Value = key_resp
        .json()
        .await
        .map_err(|e| format!("解析 API Key 响应失败: {e}"))?;

    let key = key_data["key"]
        .as_str()
        .or_else(|| key_data["apiKey"].as_str())
        .ok_or_else(|| "创建响应中缺少 key 字段".to_string())?;

    Ok(QaDeviceTokenPollResult {
        status: "success".into(),
        api_key: Some(key.to_string()),
        error: None,
    })
}

/// Sanitize task id by stripping URL fragments or anchor parameters (e.g. `1243266098##anchor1086731163` or `1243266098%23%23...`)
pub fn sanitize_task_id(tid: &str) -> &str {
    let mut s = tid.trim();
    if let Some(pos) = s.find("##") {
        s = &s[..pos];
    }
    if let Some(pos) = s.find("%23%23") {
        s = &s[..pos];
    }
    if let Some(pos) = s.find('#') {
        s = &s[..pos];
    }
    s.trim()
}

/// Normalize stem according to uooc-qa-share specification:
/// strip Markdown images (drop alt), strip HTML tags/entities, collapse whitespace, lowercase.
pub fn normalize_stem(raw: &str) -> String {
    super::richtext::normalize_stem(raw)
}

/// Compute SHA-256 hash of normalized stem.
pub fn hash_stem(raw: &str) -> String {
    let normalized = normalize_stem(raw);
    let mut hasher = Sha256::new();
    hasher.update(normalized.as_bytes());
    szu_core::hex::encode(&hasher.finalize())
}

/// 文本是否包含 Markdown 图片语法。
pub fn has_markdown_images(text: &str) -> bool {
    !super::richtext::find_markdown_images(text).is_empty()
}

/// Compute a deterministic 512-dimensional L2-normalized semantic feature vector.
pub fn compute_local_embedding(text: &str) -> Vec<f32> {
    let normalized = normalize_stem(text);
    let mut vector = vec![0.0_f32; EMBEDDING_DIMENSIONS];
    if normalized.is_empty() {
        vector[0] = 1.0;
        return vector;
    }

    let chars: Vec<char> = normalized.chars().collect();
    let n = chars.len();

    // 1-gram, 2-gram, 3-gram feature projection
    for gram_len in 1..=3 {
        if n < gram_len {
            continue;
        }
        for i in 0..=(n - gram_len) {
            let sub: String = chars[i..i + gram_len].iter().collect();
            let mut hasher = Sha256::new();
            hasher.update(sub.as_bytes());
            let hash_bytes = hasher.finalize();

            // Project each n-gram into 4 independent positions with alternating weights
            for seed in 0..4 {
                let offset = seed * 8;
                let chunk = &hash_bytes[offset..offset + 4];
                let idx = u32::from_le_bytes(chunk.try_into().unwrap()) as usize % EMBEDDING_DIMENSIONS;
                let sign = if (hash_bytes[offset + 4] & 1) == 0 { 1.0_f32 } else { -1.0_f32 };
                let weight = match gram_len {
                    1 => 1.0_f32,
                    2 => 1.5_f32,
                    _ => 2.0_f32,
                };
                vector[idx] += sign * weight;
            }
        }
    }

    // L2 normalize vector
    let norm_sq: f32 = vector.iter().map(|v| v * v).sum();
    if norm_sq > 0.0 {
        let norm = norm_sq.sqrt();
        for val in &mut vector {
            *val /= norm;
        }
    } else {
        vector[0] = 1.0;
    }

    vector
}

/// Cosine similarity between two unit vectors (dot product).
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    (dot as f64).clamp(-1.0, 1.0)
}

/// 构建用于计算语义向量的文本：将题干与各选项一并组装，提高向量检索的命中率。
pub fn build_embedding_text(
    stem: Option<&str>,
    options: Option<&[QaUploadOption]>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(s) = stem {
        let without_images = super::richtext::strip_markdown_images(s, true);
        let trimmed = without_images.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed.to_string());
        }
    }

    if let Some(opts) = options {
        let mut opt_lines: Vec<String> = Vec::new();
        for opt in opts {
            let id = opt.id.trim();
            let without_images = super::richtext::strip_markdown_images(&opt.text, true);
            let text = without_images.trim();
            if text.is_empty() {
                continue;
            }
            if !id.is_empty() {
                let starts_with_prefix = text
                    .chars()
                    .next()
                    .map(|c| c.to_ascii_uppercase() == id.chars().next().unwrap_or(' ').to_ascii_uppercase())
                    .unwrap_or(false)
                    && (text.starts_with(&format!("{id}."))
                        || text.starts_with(&format!("{id}、"))
                        || text.starts_with(&format!("{id}:"))
                        || text.starts_with(&format!("{id}："))
                        || text.starts_with(&format!("{id} ")));

                if starts_with_prefix {
                    opt_lines.push(text.to_string());
                } else {
                    opt_lines.push(format!("{id}. {text}"));
                }
            } else {
                opt_lines.push(text.to_string());
            }
        }
        if !opt_lines.is_empty() {
            parts.push(opt_lines.join("\n"));
        }
    }

    parts.join("\n")
}

pub use rig_core::vector_store::in_memory_store::InMemoryVectorStore;

// ─────────────────────────────────────────────────────────────
// Rig In-Memory + SQLite 题库 RAG 文档与持久化
// ─────────────────────────────────────────────────────────────

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct QuestionRagDocument {
    pub question_id: String,
    pub tid: Option<String>,
    pub cid: Option<String>,
    pub stem: String,
    pub question_type: String,
    pub options: Vec<String>,
    pub answers: Vec<String>,
}

impl QuestionRagDocument {
    pub fn to_embed_text(&self) -> String {
        let opts = self.options.join("\n");
        if opts.is_empty() {
            self.stem.clone()
        } else {
            format!("{}\n选项：\n{}", self.stem, opts)
        }
    }
}

pub fn vector_to_blob(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for f in vec {
        bytes.extend_from_slice(&f.to_le_bytes());
    }
    bytes
}

pub fn blob_to_vector(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes(chunk.try_into().unwrap_or_default()))
        .collect()
}

pub fn query_rag_candidates(
    store: &InMemoryVectorStore<QuestionRagDocument>,
    query: &str,
    limit: usize,
    threshold: f64,
) -> Vec<(f64, QuestionRagDocument)> {
    let q_vec_f32 = compute_local_embedding(query);
    let mut scored: Vec<(f64, QuestionRagDocument)> = Vec::new();

    let q_norm = normalize_stem(query);

    for (_id, doc, embs) in store.iter() {
        let mut best_sim = -1.0_f64;
        for emb in embs {
            let sim = cosine_similarity_f32_f64(&q_vec_f32, &emb.vec);
            if sim > best_sim {
                best_sim = sim;
            }
        }
        let stem_norm = normalize_stem(&doc.stem);
        let keyword_match = !stem_norm.is_empty() && (stem_norm.contains(&q_norm) || q_norm.contains(&stem_norm));
        if best_sim >= threshold || keyword_match {
            let final_score = if keyword_match && best_sim < 0.5 { 0.5 } else { best_sim };
            scored.push((final_score, doc.clone()));
        }
    }

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(limit);
    scored
}

fn cosine_similarity_f32_f64(a: &[f32], b: &[f64]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f64 = a.iter().zip(b.iter()).map(|(&x, &y)| (x as f64) * y).sum();
    dot.clamp(-1.0, 1.0)
}

/// Automatically acquire or verify an API key via /api/auth/anonymous-key.
pub async fn ensure_api_key(server_url: &str, stored_key: Option<&str>) -> Option<String> {
    if let Some(key) = stored_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }

    let auth_base = resolve_auth_base(server_url);
    let url = format!("{auth_base}/anonymous-key");
    let client = http_client().ok()?;
    let resp = client
        .post(&url)
        .header("content-type", "application/json")
        .body("{}")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let data = resp.json::<serde_json::Value>().await.ok()?;
    data.get("apiKey")
        .or_else(|| data.get("key"))
        .or_else(|| data.get("token"))
        .or_else(|| data.get("data").and_then(|d| d.get("apiKey").or_else(|| d.get("key"))))
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

/// Query QA platform for questions and known answers of a task group.
pub async fn query_task_answers(
    server_url: &str,
    api_key: Option<&str>,
    tid: &str,
    cid: Option<&str>,
) -> Result<Vec<QaQuestion>, String> {
    let api_base = resolve_api_base(server_url);
    let client = http_client()?;

    // 1. 如果指定了 cid，优先请求带课程作用域的接口 /api/courses/{cid}/tasks/{tid}
    if let Some(c) = cid.filter(|s| !s.trim().is_empty()) {
        let course_url = format!("{api_base}/courses/{c}/tasks/{tid}");
        let mut req = client.get(&course_url);
        if let Some(key) = api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                req = req.header("x-api-key", trimmed);
            }
        }
        if let Ok(resp) = req.send().await {
            if resp.status().is_success() {
                if let Ok(bytes) = resp.bytes().await {
                    if let Ok(data) = serde_json::from_slice::<QaTaskResponse>(&bytes) {
                        if data.error.is_none() && !data.questions.is_empty() {
                            return Ok(data.questions);
                        }
                    }
                }
            }
        }
    }

    // 2. 回退请求通用题单接口 /api/tasks/{tid}（跨课程、全题库收录的标准入口）
    let task_url = format!("{api_base}/tasks/{tid}");
    let mut req = client.get(&task_url);
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            req = req.header("x-api-key", trimmed);
        }
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("请求题库共享平台失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("题库请求失败，状态码: {}", resp.status()));
    }

    let resp_bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("读取题库响应内容失败: {e}"))?;
    let resp_text = String::from_utf8_lossy(&resp_bytes);

    let data: QaTaskResponse = match serde_json::from_slice(&resp_bytes) {
        Ok(d) => d,
        Err(e) => {
            return Err(format!("解析题库数据失败: {e}，响应原内容: {resp_text}"));
        }
    };

    // 如果服务端返回业务上的未找到，表示服务端题库暂未收录该题单，连接本身是成功的
    if let Some(ref err) = data.error {
        if err.contains("not found") {
            return Ok(vec![]);
        }
    }

    Ok(data.questions)
}

/// Upload question results in batch to /api/upload/batch.
pub async fn upload_batch(
    server_url: &str,
    api_key: Option<&str>,
    payload: &QaBatchUploadPayload,
    service: Option<&crate::uooc::Service>,
) -> Result<QaBatchUploadResponse, String> {
    let api_base = resolve_api_base(server_url);
    let url = format!("{api_base}/upload/batch");

    let payload_json = serde_json::to_string_pretty(payload)
        .or_else(|_| serde_json::to_string(payload))
        .unwrap_or_default();
    if let Some(svc) = service {
        svc.log_debug(
            "bank",
            format!(
                "[uooc-qa-share POST] 发送题库批量上传请求: URL={url}, tid={}, cid={:?}, task_name={:?}, 包含题目数={}\n请求体详情 (Payload):\n{payload_json}",
                payload.tid,
                payload.cid,
                payload.task_name,
                payload.questions.len(),
            ),
        );
    }

    let client = http_client()?;
    let mut req = client.post(&url).json(payload);
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            req = req.header("x-api-key", trimmed);
        }
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            let err_msg = format!("上报题库数据失败: {e}");
            if let Some(svc) = service {
                svc.log_debug(
                    "bank",
                    format!("[uooc-qa-share POST] 请求发生错误: URL={url}, 错误={err_msg}"),
                );
            }
            return Err(err_msg);
        }
    };

    let status = resp.status();
    let resp_bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => {
            let err_msg = format!("读取上报题库响应内容失败: {e}");
            if let Some(svc) = service {
                svc.log_debug(
                    "bank",
                    format!("[uooc-qa-share POST] 读取响应失败: URL={url}, HTTP状态码={status}, 错误={err_msg}"),
                );
            }
            return Err(err_msg);
        }
    };

    let resp_text = String::from_utf8_lossy(&resp_bytes);
    if let Some(svc) = service {
        svc.log_debug(
            "bank",
            format!(
                "[uooc-qa-share POST] 收到响应: URL={url}, HTTP状态码={}, 响应体:\n{resp_text}",
                status.as_u16(),
            ),
        );
    }

    if !status.is_success() {
        return Err(format!("上报题库数据被拒绝，状态码: {}, 响应: {}", status, resp_text));
    }

    let data = serde_json::from_slice::<QaBatchUploadResponse>(&resp_bytes)
        .map_err(|e| format!("解析上报结果失败: {e}，响应原内容: {resp_text}"))?;
    if !data.ok {
        log::warn!(
            "题库上传被服务端拒绝: {}",
            data.error.as_deref().unwrap_or("未知原因")
        );
    }
    Ok(data)
}

#[derive(Default)]
pub struct MatchResult {
    pub matched_answers: Answers,
    pub wrong_options: BTreeMap<String, Vec<String>>,
    pub reviews: Vec<Review>,
}

/// Match local paper questions with questions from the QA platform.
pub fn match_answers(
    qa_questions: &[QaQuestion],
    local_questions: &[Question],
) -> MatchResult {
    let mut result = MatchResult::default();

    for local_q in local_questions {
        let local_hash = hash_stem(&local_q.text);
        let local_norm = normalize_stem(&local_q.text);
        // 纯图片题/空题干的规范化结果为空，若参与 stem 匹配会让所有空题干互相命中。
        let allow_stem_match = !local_norm.is_empty();

        // Find best match in qa_questions:
        // 1. Direct question_id equality (or substring)
        // 2. stemHash equality
        // 3. normalized stem equality
        let matched = qa_questions.iter().find(|qa| {
            if let Some(ref qid) = qa.question_id {
                if qid == &local_q.id
                    || local_q.id.contains(qid.as_str())
                    || qid.contains(local_q.id.as_str())
                {
                    return true;
                }
            }
            if allow_stem_match {
                if let Some(ref sh) = qa.stem_hash {
                    if sh == &local_hash {
                        return true;
                    }
                }
                if let Some(ref stem) = qa.stem {
                    if normalize_stem(stem) == local_norm {
                        return true;
                    }
                }
            }
            false
        });

        let Some(qa) = matched else {
            continue;
        };

        // Extract correct answers
        let correct_ans = qa.answers.iter().find(|a| a.is_correct && !a.values.is_empty());
        let qa_opts = qa.options.as_deref();
        if let Some(correct) = correct_ans {
            let mapped_values = map_option_values(&correct.values, &local_q.options, qa_opts);
            if !mapped_values.is_empty() || local_q.kind == Kind::Text || local_q.kind == Kind::Subjective {
                let ans = if local_q.kind == Kind::Text || local_q.kind == Kind::Subjective {
                    correct.values.clone()
                } else {
                    mapped_values
                };
                result.matched_answers.insert(local_q.id.clone(), ans.clone());
                result.reviews.push(Review {
                    question_id: local_q.id.clone(),
                    answers: ans,
                    probabilities: Default::default(),
                    message: "题库命中标准答案".into(),
                });
            }
        }

        // Extract wrong answers (pruning candidates)
        let wrongs: Vec<String> = qa
            .answers
            .iter()
            .filter(|a| !a.is_correct)
            .flat_map(|a| map_option_values(&a.values, &local_q.options, qa_opts))
            .collect();
        if !wrongs.is_empty() {
            let mut unique_wrongs = wrongs.clone();
            unique_wrongs.sort();
            unique_wrongs.dedup();
            result
                .wrong_options
                .insert(local_q.id.clone(), unique_wrongs.clone());

            // 逻辑排除推导：
            // 1. 若为判断题（2个选项），确认到 1 个错误答案，自动确定另外一个为唯一正确答案；
            // 2. 若为单选题（N个选项），确认到 N - 1 个错误选项，自动确定剩下的唯一个为唯一正确答案！
            let total_opts = local_q.options.len();
            let is_judge = local_q.kind == Kind::Single && total_opts == 2 && {
                let opt0 = local_q.options[0].text.trim().to_lowercase();
                let opt1 = local_q.options[1].text.trim().to_lowercase();
                (opt0.contains("正确") || opt0.contains("对") || opt0 == "t" || opt0 == "true" || opt0 == "a")
                    && (opt1.contains("错误") || opt1.contains("错") || opt1 == "f" || opt1 == "false" || opt1 == "b")
            };
            let is_single = local_q.kind == Kind::Single;

            let auto_deduced = if !result.matched_answers.contains_key(&local_q.id) {
                if (is_judge && !unique_wrongs.is_empty()) || (is_single && total_opts >= 2 && unique_wrongs.len() >= total_opts - 1) {
                    local_q.options.iter().find(|o| !unique_wrongs.contains(&o.id))
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(deduced_opt) = auto_deduced {
                let ans = vec![deduced_opt.id.clone()];
                result.matched_answers.insert(local_q.id.clone(), ans.clone());
                result.reviews.push(Review {
                    question_id: local_q.id.clone(),
                    answers: ans,
                    probabilities: Default::default(),
                    message: if is_judge {
                        "题库已排除错误选项，自动推导出唯一正确答案".into()
                    } else {
                        format!("题库已排除 {} 个错误选项，自动推导出唯一正确答案", unique_wrongs.len())
                    },
                });
            } else if !result.matched_answers.contains_key(&local_q.id) {
                let label_text = unique_wrongs
                    .iter()
                    .map(|id| {
                        local_q
                            .options
                            .iter()
                            .find(|o| o.id == *id)
                            .map(|o| o.text.as_str())
                            .unwrap_or(id.as_str())
                    })
                    .collect::<Vec<_>>()
                    .join("、");
                result.reviews.push(Review {
                    question_id: local_q.id.clone(),
                    answers: unique_wrongs.clone(),
                    probabilities: Default::default(),
                    message: format!("题库已排除错误选项：{label_text}，请勿选择"),
                });
            }
        }
    }

    result
}

pub fn is_option_match(opt: &OptionItem, target: &str) -> bool {
    let t = target.trim();
    if t.is_empty() {
        return false;
    }
    if opt.id.eq_ignore_ascii_case(t) || opt.text.trim() == t {
        return true;
    }
    let clean_target = strip_html_tags(t);
    let clean_opt = strip_html_tags(&opt.text);
    if !clean_opt.is_empty() && !clean_target.is_empty() {
        if clean_opt.trim() == clean_target.trim()
            || clean_opt.trim().eq_ignore_ascii_case(clean_target.trim())
        {
            return true;
        }
    }
    let norm_opt = normalize_stem(&opt.text);
    let norm_target = normalize_stem(t);
    !norm_opt.is_empty() && norm_opt == norm_target
}

pub fn map_answers_to_option_ids(
    answers: &[String],
    options: &[OptionItem],
) -> Vec<String> {
    let mut mapped = Vec::new();
    for ans in answers {
        let ans_trim = ans.trim();
        if ans_trim.is_empty() {
            continue;
        }
        if let Some(opt) = options.iter().find(|o| is_option_match(o, ans_trim)) {
            if !mapped.contains(&opt.id) {
                mapped.push(opt.id.clone());
            }
        } else {
            mapped.push(ans_trim.to_string());
        }
    }
    mapped
}

fn map_option_values(
    values: &[String],
    local_options: &[OptionItem],
    qa_options: Option<&[QaOption]>,
) -> Vec<String> {
    if local_options.is_empty() {
        return values.to_vec();
    }
    let mut mapped = Vec::new();
    for v in values {
        let v_trim = v.trim();
        if v_trim.is_empty() {
            continue;
        }

        // 1. 优先直接文本比对（防选项乱序核心机制）
        let norm_v = normalize_stem(v_trim);
        let mut matched_opt = local_options.iter().find(|o| {
            let norm_o = normalize_stem(&o.text);
            if !norm_o.is_empty() && (norm_o == norm_v || o.text.trim() == v_trim) {
                return true;
            }
            if norm_v.len() >= 4 && (norm_o.contains(&norm_v) || norm_v.contains(&norm_o)) {
                return true;
            }
            false
        });

        // 2. 若 v 未直接命中本地选项文本，且题库提供了旧选项列表：
        // 在题库旧选项中查找 id 等于 v 的项，取出其文本再与本地选项做文本比对
        if matched_opt.is_none() {
            if let Some(qa_opts) = qa_options {
                if let Some(old_qa_opt) = qa_opts.iter().find(|qo| qo.id.eq_ignore_ascii_case(v_trim)) {
                    let norm_old = normalize_stem(&old_qa_opt.text);
                    matched_opt = local_options.iter().find(|o| {
                        let norm_o = normalize_stem(&o.text);
                        !norm_old.is_empty()
                            && (norm_o == norm_old || o.text.trim() == old_qa_opt.text.trim())
                    });
                }
            }
        }

        // 3. 命中选项文本，取出当前选项在当前试卷中的真实 ID
        if let Some(opt) = matched_opt {
            if !mapped.contains(&opt.id) {
                mapped.push(opt.id.clone());
            }
            continue;
        }

        // 4. 回退匹配：匹配选项精确 ID
        if let Some(opt) = local_options.iter().find(|o| o.id == v_trim || o.id.eq_ignore_ascii_case(v_trim)) {
            if !mapped.contains(&opt.id) {
                mapped.push(opt.id.clone());
            }
            continue;
        }

        // 5. 回退匹配：按字母下标（A -> 0, B -> 1 等）
        if v_trim.len() == 1 {
            let ch = v_trim.chars().next().unwrap().to_ascii_uppercase();
            if ch.is_ascii_alphabetic() {
                let idx = (ch as u8 - b'A') as usize;
                if idx < local_options.len() {
                    let opt_id = local_options[idx].id.clone();
                    if !mapped.contains(&opt_id) {
                        mapped.push(opt_id);
                    }
                    continue;
                }
            }
        }

        // 6. 判断题语义比对
        if v_trim == "正确" || v_trim == "对" || v_trim.eq_ignore_ascii_case("true") || v_trim.eq_ignore_ascii_case("t") {
            if let Some(opt) = local_options.iter().find(|o| o.text.contains("正确") || o.text.contains("对")) {
                if !mapped.contains(&opt.id) {
                    mapped.push(opt.id.clone());
                }
                continue;
            }
        } else if v_trim == "错误" || v_trim == "错" || v_trim.eq_ignore_ascii_case("false") || v_trim.eq_ignore_ascii_case("f") {
            if let Some(opt) = local_options.iter().find(|o| o.text.contains("错误") || o.text.contains("错")) {
                if !mapped.contains(&opt.id) {
                    mapped.push(opt.id.clone());
                }
                continue;
            }
        }
    }
    mapped
}

/// 提取选项文本内容作为答案载体，实现跨批次、跨账号防选项乱序
pub fn extract_answers_content(
    answers: &Answers,
    questions: &[Question],
) -> Answers {
    let mut result = Answers::new();
    for q in questions {
        if let Some(ans_list) = answers.get(&q.id) {
            let content_list: Vec<String> = ans_list
                .iter()
                .map(|val| {
                    if let Some(opt) = q.options.iter().find(|o| o.id == *val || o.id.eq_ignore_ascii_case(val)) {
                        if !opt.text.trim().is_empty() {
                            return opt.text.trim().to_string();
                        }
                    }
                    val.clone()
                })
                .collect();
            result.insert(q.id.clone(), content_list);
        }
    }
    result
}

// ─────────────────────────────────────────────────────────────
// 本地题目 ID 库管理与自动匹配上传 (Bank Matching & Sync)
// ─────────────────────────────────────────────────────────────

pub fn bank_key(tid: &str, question_id: &str) -> String {
    format!("{tid}:{question_id}")
}

fn normalize_answers_for_upload(
    q_type: &str,
    clean_opts: &[QaUploadOption],
    raw_answers: &[String],
) -> Option<Vec<serde_json::Value>> {
    if raw_answers.is_empty() {
        return None;
    }

    if q_type == "judge" {
        // 判断题规范：永远只有 A. 正确、B. 错误 两个选项，答案统一以唯一的 boolean 项存储（正确为 [true]，错误为 [false]）
        for item in raw_answers {
            let s = item.trim().to_lowercase();
            if s == "true"
                || s == "1"
                || s == "a"
                || s == "正确"
                || s == "对"
                || s == "t"
                || s.starts_with("a.")
                || s.starts_with("a、")
            {
                return Some(vec![serde_json::Value::Bool(true)]);
            }
            if s == "false"
                || s == "0"
                || s == "b"
                || s == "错误"
                || s == "错"
                || s == "f"
                || s.starts_with("b.")
                || s.starts_with("b、")
            {
                return Some(vec![serde_json::Value::Bool(false)]);
            }
        }
        return Some(vec![serde_json::Value::Bool(true)]);
    }

    if q_type == "single" || q_type == "multiple" {
        // 单选/多选题答案：仅需保存对应 options[].id 值的选项（如 ["A"] 或 ["A", "C"]），严禁在答案项中保存实际选项文本内容
        let mut chosen_ids = Vec::new();
        for raw in raw_answers {
            let raw_trim = raw.trim();
            if raw_trim.is_empty() {
                continue;
            }

            // 1. 直接匹配 option.id（如 "A"）
            if let Some(opt) = clean_opts.iter().find(|o| o.id.eq_ignore_ascii_case(raw_trim)) {
                if !chosen_ids.contains(&opt.id) {
                    chosen_ids.push(opt.id.clone());
                }
                continue;
            }

            // 2. 匹配选项文本内容（忽略 Markdown 图片与 HTML 差异）
            let raw_clean = strip_html_tags(raw_trim);
            let raw_norm = normalize_stem(raw_trim);
            if let Some(opt) = clean_opts.iter().find(|o| {
                o.text.trim() == raw_clean
                    || o.text.replace(' ', "") == raw_clean.replace(' ', "")
                    || (!raw_norm.is_empty() && normalize_stem(&o.text) == raw_norm)
            }) {
                if !chosen_ids.contains(&opt.id) {
                    chosen_ids.push(opt.id.clone());
                }
                continue;
            }

            // 3. 前缀匹配如 "A. 选项A内容" 或 "A、选项A内容"
            if let Some(caps) = Regex::new(r"^([A-Za-z0-9]+)[.、:：\s]").ok().and_then(|re| re.captures(raw_trim)) {
                let candidate = &caps[1];
                if let Some(opt) = clean_opts.iter().find(|o| o.id.eq_ignore_ascii_case(candidate)) {
                    if !chosen_ids.contains(&opt.id) {
                        chosen_ids.push(opt.id.clone());
                    }
                    continue;
                }
            }

            // 4. 字母解析（如单选 "A" 或多选无空格拼接 "ABC"）
            if raw_trim.len() <= 6 && raw_trim.chars().all(|c| c.is_ascii_alphabetic()) {
                for ch in raw_trim.chars() {
                    let letter = ch.to_ascii_uppercase().to_string();
                    if clean_opts.iter().any(|o| o.id == letter) {
                        if !chosen_ids.contains(&letter) {
                            chosen_ids.push(letter);
                        }
                    }
                }
            }
        }

        if chosen_ids.is_empty() {
            None
        } else {
            Some(chosen_ids.into_iter().map(serde_json::Value::String).collect())
        }
    } else {
        // 填空题 (text)：保存纯文本数组
        let text_vals: Vec<serde_json::Value> = raw_answers
            .iter()
            .map(|s| strip_html_tags(s))
            .filter(|s| !s.is_empty())
            .map(serde_json::Value::String)
            .collect();
        if text_vals.is_empty() {
            None
        } else {
            Some(text_vals)
        }
    }
}

/// Helper to construct a `QaUploadQuestion` adhering to uooc-qa-share specifications:
/// 1. HTML tags in stem and options are strictly stripped; Markdown images are preserved
///    and rewritten to the request's `temp_pic_id` references.
/// 2. Choice answers (single/multiple) MUST contain only option IDs (e.g. ["A"], ["B"]), never option text.
/// 3. Judge questions MUST have options A. 正确, B. 错误, and answers must be a single boolean [true] or [false].
/// 4. Text questions MUST NOT have options, and blanks matches answer count.
pub fn build_qa_upload_question(
    q: &Question,
    correct_answers: Option<&[String]>,
    wrong_answers: Option<&[String]>,
    with_embedding: bool,
    ctx: &mut UploadContext,
) -> QaUploadQuestion {
    let upload_stem = prepare_rich_text_for_upload(&q.text, &[], ctx);

    let mut prepared_options: Vec<QaUploadOption> = q
        .options
        .iter()
        .enumerate()
        .map(|(idx, opt)| {
            let id = clean_rich_text(&opt.id);
            let id = if id.is_empty() {
                ((b'A' + idx as u8) as char).to_string()
            } else {
                id
            };
            QaUploadOption {
                id,
                text: prepare_rich_text_for_upload(&opt.text, &[], ctx),
            }
        })
        .collect();

    let mut q_type = match q.kind {
        Kind::Multiple => "multiple",
        Kind::Text | Kind::Subjective => "text",
        Kind::Single => "single",
    };

    if q.kind == Kind::Single && prepared_options.len() == 2 {
        let opt0 = strip_markdown_images(&prepared_options[0].text, false).to_lowercase();
        let opt1 = strip_markdown_images(&prepared_options[1].text, false).to_lowercase();
        let is_judge = (opt0.contains("正确") || opt0.contains("对") || opt0 == "t" || opt0 == "true" || opt0 == "a")
            && (opt1.contains("错误") || opt1.contains("错") || opt1 == "f" || opt1 == "false" || opt1 == "b");
        if is_judge {
            q_type = "judge";
        }
    }

    let (clean_opts, options_for_payload) = if q_type == "judge" {
        let opts = vec![
            QaUploadOption { id: "A".into(), text: "正确".into() },
            QaUploadOption { id: "B".into(), text: "错误".into() },
        ];
        (opts.clone(), Some(opts))
    } else if q_type == "text" {
        prepared_options.clear();
        (Vec::new(), None)
    } else {
        let mut opts = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for opt in prepared_options.drain(..) {
            if !opt.text.is_empty() && seen.insert(opt.id.clone()) {
                opts.push(opt);
            }
        }
        let payload_opts = if opts.len() >= 2 { Some(opts.clone()) } else { None };
        (opts, payload_opts)
    };

    let norm_correct = correct_answers.and_then(|ans| normalize_answers_for_upload(q_type, &clean_opts, ans));
    let norm_wrong = wrong_answers.and_then(|ans| normalize_answers_for_upload(q_type, &clean_opts, ans));

    let blanks = if q_type == "text" {
        Some(norm_correct.as_ref().map_or(q.blanks.max(1), |a| a.len()))
    } else {
        None
    };

    let embedding_text = build_embedding_text(
        if upload_stem.is_empty() { None } else { Some(&upload_stem) },
        options_for_payload.as_deref(),
    );
    let embedding = if with_embedding && !embedding_text.is_empty() {
        Some(compute_local_embedding(&embedding_text))
    } else {
        None
    };

    QaUploadQuestion {
        question_id: q.id.clone(),
        question_type: q_type.to_string(),
        stem: if upload_stem.is_empty() { None } else { Some(upload_stem) },
        options: options_for_payload,
        blanks,
        correct_answers: norm_correct,
        wrong_answers: norm_wrong,
        embedding,
    }
}

pub fn build_upload_question_from_local_bank(
    q: &LocalBankQuestion,
    ctx: &mut UploadContext,
) -> QaUploadQuestion {
    let upload_stem = q
        .stem
        .as_deref()
        .map(|stem| prepare_rich_text_for_upload(stem, &q.images, ctx))
        .unwrap_or_default();
    let mut prepared_options: Vec<QaUploadOption> = q
        .options
        .as_deref()
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(idx, opt)| {
            let id = clean_rich_text(&opt.id);
            let id = if id.is_empty() {
                ((b'A' + idx as u8) as char).to_string()
            } else {
                id
            };
            QaUploadOption {
                id,
                text: prepare_rich_text_for_upload(&opt.text, &q.images, ctx),
            }
        })
        .collect();

    let mut q_type = match q.question_type.as_str() {
        "11" | "multiple" => "multiple",
        "20" | "judge" => "judge",
        "30" | "text" => "text",
        _ => "single",
    };

    if q_type == "single" && prepared_options.len() == 2 {
        let opt0 = strip_markdown_images(&prepared_options[0].text, false).to_lowercase();
        let opt1 = strip_markdown_images(&prepared_options[1].text, false).to_lowercase();
        if (opt0.contains("正确") || opt0.contains("对") || opt0 == "t" || opt0 == "true" || opt0 == "a")
            && (opt1.contains("错误") || opt1.contains("错") || opt1 == "f" || opt1 == "false" || opt1 == "b")
        {
            q_type = "judge";
        }
    }

    let (clean_opts, options_for_payload) = if q_type == "judge" {
        let opts = vec![
            QaUploadOption { id: "A".into(), text: "正确".into() },
            QaUploadOption { id: "B".into(), text: "错误".into() },
        ];
        (opts.clone(), Some(opts))
    } else if q_type == "text" {
        prepared_options.clear();
        (Vec::new(), None)
    } else {
        let mut opts = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for opt in prepared_options.drain(..) {
            if !opt.text.is_empty() && seen.insert(opt.id.clone()) {
                opts.push(opt);
            }
        }
        let payload_opts = if opts.len() >= 2 { Some(opts.clone()) } else { None };
        (opts, payload_opts)
    };

    let (norm_correct, norm_wrong) = if let Some(ans_obj) = q.answers.iter().find(|a| a.is_correct) {
        let raw_strs: Vec<String> = ans_obj.values.iter().map(|v| match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Bool(b) => if *b { "A".to_string() } else { "B".to_string() },
            serde_json::Value::Number(n) => n.to_string(),
            other => other.to_string(),
        }).collect();
        // 存在标准答案时，排除答案不再上传
        (normalize_answers_for_upload(q_type, &clean_opts, &raw_strs), None)
    } else if !q.correct_answers.is_empty() {
        (normalize_answers_for_upload(q_type, &clean_opts, &q.correct_answers), None)
    } else {
        // 未获得标准答案时，提取错误排除项进行上传
        let wrong_strs: Vec<String> = q.answers.iter().filter(|a| !a.is_correct).flat_map(|a| {
            a.values.iter().map(|v| match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Bool(b) => if *b { "A".to_string() } else { "B".to_string() },
                serde_json::Value::Number(n) => n.to_string(),
                other => other.to_string(),
            })
        }).collect();
        let norm_w = if !wrong_strs.is_empty() {
            normalize_answers_for_upload(q_type, &clean_opts, &wrong_strs)
        } else {
            None
        };
        (None, norm_w)
    };

    let blanks = if q_type == "text" {
        Some(norm_correct.as_ref().map_or(q.blanks.max(1), |a| a.len()))
    } else {
        None
    };

    let embedding_text = build_embedding_text(
        if upload_stem.is_empty() { None } else { Some(&upload_stem) },
        options_for_payload.as_deref(),
    );
    let embedding = if !embedding_text.is_empty() {
        Some(compute_local_embedding(&embedding_text))
    } else {
        None
    };

    QaUploadQuestion {
        question_id: q.question_id.clone(),
        question_type: q_type.to_string(),
        stem: if upload_stem.is_empty() { None } else { Some(upload_stem) },
        options: options_for_payload,
        blanks,
        correct_answers: norm_correct,
        wrong_answers: norm_wrong,
        embedding,
    }
}

/// Helper to construct a `QaBatchUploadPayload` from questions, correct answers, and optional wrong answers.
pub fn build_batch_upload_payload_with_details(
    tid: &str,
    cid: Option<&str>,
    task_name: Option<&str>,
    course_name: Option<&str>,
    questions: &[Question],
    answers: &Answers,
    wrong_answers: &Answers,
) -> QaBatchUploadPayload {
    let mut ctx = UploadContext::new();
    let upload_questions: Vec<QaUploadQuestion> = questions
        .iter()
        .map(|q| {
            let q_answers = answers.get(&q.id).map(|v| v.as_slice());
            // 规范要求 1：若已确定标准答案，则不再携带/上传排除答案
            let q_wrongs = if q_answers.is_some_and(|a| !a.is_empty()) {
                None
            } else {
                wrong_answers.get(&q.id).map(|v| v.as_slice())
            };
            build_qa_upload_question(q, q_answers, q_wrongs, true, &mut ctx)
        })
        .collect();
    let images = ctx.into_images();

    QaBatchUploadPayload {
        tid: tid.to_string(),
        cid: cid.map(str::to_string),
        task_name: task_name.map(str::to_string),
        course_name: course_name.map(str::to_string),
        questions: upload_questions,
        images,
    }
}

/// 录入已通过并确认答案（及已知错误选项）的测验试题到本地题库表，标记 uploaded 状态
pub async fn record_passed_quiz_with_details(
    qa_db: &super::db::QaDatabase,
    cid: &str,
    task_id: &str,
    questions: &[Question],
    answers: &Answers,
    wrong_answers: &Answers,
    course_name: Option<&str>,
) -> Result<usize, String> {
    let clean_tid = sanitize_task_id(task_id);
    let bank = qa_db.load_all_bank_questions().await.unwrap_or_default();
    let mut count = 0;
    let now = chrono::Utc::now().timestamp_millis();
    let content_answers = extract_answers_content(answers, questions);

    for q in questions {
        let key = bank_key(clean_tid, &q.id);
        let existing = bank.get(&key);
        let mut ans = content_answers
            .get(&q.id)
            .cloned()
            .or_else(|| existing.map(|e| e.correct_answers.clone()))
            .unwrap_or_default();

        let wrongs = wrong_answers.get(&q.id);

        // 关键清理保护：如果已知错误答案曾经被错误写入 correct_answers，坚决移除！
        if let Some(w_list) = wrongs {
            ans.retain(|a| {
                !w_list.iter().any(|w| {
                    w.eq_ignore_ascii_case(a)
                        || q.options.iter().any(|o| {
                            (o.id.eq_ignore_ascii_case(w) || o.text.trim() == w.trim())
                                && (o.id.eq_ignore_ascii_case(a) || o.text.trim() == a.trim())
                        })
                })
            });
        }

        let has_confirmed_correct = !ans.is_empty();

        let already_uploaded = existing
            .map(|old| old.uploaded && old.correct_answers == ans && has_confirmed_correct)
            .unwrap_or(false);

        let c_name = course_name
            .map(str::to_string)
            .or_else(|| existing.and_then(|e| e.course_name.clone()));

        let q_type_str = match q.kind {
            Kind::Single => {
                if q.options.len() == 2 {
                    let opt0 = q.options[0].text.trim().to_lowercase();
                    let opt1 = q.options[1].text.trim().to_lowercase();
                    if (opt0.contains("正确") || opt0.contains("对") || opt0 == "t" || opt0 == "true" || opt0 == "a")
                        && (opt1.contains("错误") || opt1.contains("错") || opt1 == "f" || opt1 == "false" || opt1 == "b")
                    {
                        "judge"
                    } else {
                        "single"
                    }
                } else {
                    "single"
                }
            }
            Kind::Multiple => "multiple",
            Kind::Text | Kind::Subjective => "text",
        };

        let mut bank_answers = Vec::new();
        if has_confirmed_correct {
            // 规范要求 1：当通过官方 API 确定标准答案后，排除答案不用再存，直接淘汰清理！
            let values: Vec<serde_json::Value> = if q_type_str == "judge" {
                ans.iter().map(|s| {
                    let st = s.trim().to_lowercase();
                    let b = st == "a" || st == "true" || st == "正确" || st == "对" || st == "t" || st.starts_with("a.");
                    serde_json::Value::Bool(b)
                }).collect()
            } else if q_type_str == "single" || q_type_str == "multiple" {
                ans.iter().map(|s| {
                    if let Some(opt) = q.options.iter().find(|o| is_option_match(o, s)) {
                        serde_json::Value::String(opt.id.clone())
                    } else {
                        serde_json::Value::String(s.clone())
                    }
                }).collect()
            } else {
                ans.iter().map(|s| serde_json::Value::String(s.clone())).collect()
            };

            bank_answers.push(LocalBankAnswer {
                id: None,
                values,
                is_correct: true,
                source: "local".into(),
                confidence: 1.0,
            });
        } else {
            // 尚未确定标准答案时，记录已知错误选项为 is_correct = false，并合并已有排除项
            let mut all_wrongs: Vec<String> = Vec::new();
            if let Some(w_list) = wrongs {
                for w in w_list {
                    if !all_wrongs.contains(w) {
                        all_wrongs.push(w.clone());
                    }
                }
            }
            if let Some(old) = existing {
                for a in &old.answers {
                    if !a.is_correct {
                        for v in &a.values {
                            let s = match v {
                                serde_json::Value::String(str_val) => str_val.clone(),
                                serde_json::Value::Bool(b) => if *b { "A".into() } else { "B".into() },
                                other => other.to_string(),
                            };
                            if !all_wrongs.contains(&s) {
                                all_wrongs.push(s);
                            }
                        }
                    }
                }
            }

            for w in all_wrongs {
                let val = if let Some(opt) = q.options.iter().find(|o| is_option_match(o, &w)) {
                    serde_json::Value::String(opt.id.clone())
                } else {
                    serde_json::Value::String(w)
                };
                bank_answers.push(LocalBankAnswer {
                    id: None,
                    values: vec![val],
                    is_correct: false,
                    source: "local".into(),
                    confidence: 1.0,
                });
            }
        }

        let mut canonicalizer = super::richtext::LocalTextCanonicalizer::new();
        let stem_text = canonicalizer.canonicalize(&q.text);
        let options: Vec<QaUploadOption> = q
            .options
            .iter()
            .map(|o| QaUploadOption {
                id: super::richtext::clean_rich_text(&o.id),
                text: canonicalizer.canonicalize(&o.text),
            })
            .collect();
        let images = canonicalizer.into_images();

        let record = LocalBankQuestion {
            cid: cid.to_string(),
            course_name: c_name,
            tid: clean_tid.to_string(),
            task_name: None,
            question_id: q.id.clone(),
            question_type: q_type_str.into(),
            stem: if stem_text.trim().is_empty() { None } else { Some(stem_text) },
            options: if options.is_empty() { None } else { Some(options) },
            blanks: q.blanks,
            answers: bank_answers,
            correct_answers: ans,
            images,
            uploaded: already_uploaded,
            updated_at_ms: now,
        };
        let _ = qa_db.upsert_bank_question(&record, Some(cid), Some(clean_tid)).await;
        count += 1;
    }

    Ok(count)
}

/// 录入已通过并确认答案的测验试题到本地题库表，标记 uploaded 状态
#[cfg(test)]
pub async fn record_passed_quiz(
    qa_db: &super::db::QaDatabase,
    cid: &str,
    task_id: &str,
    questions: &[Question],
    answers: &Answers,
    course_name: Option<&str>,
) -> Result<usize, String> {
    record_passed_quiz_with_details(
        qa_db,
        cid,
        task_id,
        questions,
        answers,
        &Answers::new(),
        course_name,
    )
    .await
}

/// 针对本地维护的确认答案题目列表，调用 POST /api/automation/match 进行服务端缺失确认，
/// 并自动将服务端缺失（或本地未上传）的题库打包上传至 /api/upload/batch。
/// `force_upload` 为 true 时，本地已标记 uploaded 的题目也会重传，用于补齐服务端缺失的答案。
pub async fn sync_missing_to_server(
    qa_db: &super::db::QaDatabase,
    server_url: &str,
    api_key: Option<&str>,
    cid: Option<&str>,
    tid: Option<&str>,
    force_upload: bool,
    service: Option<&crate::uooc::Service>,
) -> Result<usize, String> {
    let bank = qa_db.load_all_bank_questions().await?;
    if bank.is_empty() {
        return Ok(0);
    }

    let candidate_keys: Vec<String> = bank
        .iter()
        .filter(|(_, q)| {
            if let Some(target_tid) = tid {
                if q.tid != target_tid {
                    return false;
                }
            } else if let Some(target_cid) = cid {
                if q.cid != target_cid {
                    return false;
                }
            }
            true
        })
        .map(|(k, _)| k.clone())
        .collect();

    if candidate_keys.is_empty() {
        return Ok(0);
    }

    let match_items: Vec<BankMatchItem> = candidate_keys
        .iter()
        .filter_map(|k| bank.get(k))
        .map(|q| BankMatchItem {
            tid: q.tid.clone(),
            question_id: q.question_id.clone(),
        })
        .collect();

    let local_qids: Vec<String> = candidate_keys
        .iter()
        .filter_map(|k| bank.get(k))
        .map(|q| q.question_id.clone())
        .collect();

    let payload = BankMatchPayload {
        cid: cid.map(str::to_string),
        tid: tid.map(str::to_string),
        items: Some(match_items.clone()),
        local_question_ids: Some(local_qids),
    };

    let api_base = resolve_api_base(server_url);
    let url = format!("{api_base}/automation/match");

    let payload_json = serde_json::to_string_pretty(&payload)
        .or_else(|_| serde_json::to_string(&payload))
        .unwrap_or_default();
    if let Some(svc) = service {
        svc.log_debug(
            "bank",
            format!(
                "[uooc-qa-share POST] 发送题目缺失比对请求: URL={url}, cid={:?}, tid={:?}, 比对题目数量={}\n请求体详情 (Payload):\n{payload_json}",
                cid,
                tid,
                match_items.len(),
            ),
        );
    }

    let client = http_client()?;
    let mut req = client.post(&url).json(&payload);
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            req = req.header("x-api-key", trimmed);
        }
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            let err_msg = format!("匹配题库请求失败: {e}");
            if let Some(svc) = service {
                svc.log_debug(
                    "bank",
                    format!("[uooc-qa-share POST] 比对请求发生错误: URL={url}, 错误={err_msg}"),
                );
            }
            return Err(err_msg);
        }
    };

    let status = resp.status();
    let resp_bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => {
            let err_msg = format!("读取比对响应失败: {e}");
            if let Some(svc) = service {
                svc.log_debug(
                    "bank",
                    format!("[uooc-qa-share POST] 读取比对响应失败: URL={url}, HTTP状态码={status}, 错误={err_msg}"),
                );
            }
            return Err(err_msg);
        }
    };

    let resp_text = String::from_utf8_lossy(&resp_bytes);
    if let Some(svc) = service {
        svc.log_debug(
            "bank",
            format!(
                "[uooc-qa-share POST] 收到比对响应: URL={url}, HTTP状态码={}, 响应体:\n{resp_text}",
                status.as_u16(),
            ),
        );
    }

    if !status.is_success() {
        return Err(format!("匹配题库响应失败，状态码: {}, 响应: {}", status, resp_text));
    }

    let match_res: BankMatchResponse = serde_json::from_slice(&resp_bytes)
        .map_err(|e| format!("解析匹配题库响应失败: {e}，响应原内容: {resp_text}"))?;

    // 汇总服务端缺失以及本地尚未成功标记上传的题目 key
    let mut to_upload_keys = std::collections::HashSet::new();
    for missing in &match_res.missing_on_server {
        let missing_tid = missing.tid.as_deref().or(tid);
        if let Some(t) = missing_tid {
            to_upload_keys.insert(bank_key(t, &missing.question_id));
        } else {
            for k in &candidate_keys {
                if let Some(q) = bank.get(k) {
                    if q.question_id == missing.question_id {
                        to_upload_keys.insert(k.clone());
                    }
                }
            }
        }
    }

    // 同时包含本地已记录但 uploaded == false 的题目
    for k in &candidate_keys {
        if let Some(q) = bank.get(k) {
            if !q.uploaded {
                to_upload_keys.insert(k.clone());
            }
        }
    }

    // 服务端明确回报该题组存在缺答案题目时，即使本地标记过 uploaded 也要重新提交，
    // 否则覆盖不了服务端已有的“无正确答案”记录。
    if force_upload {
        to_upload_keys.extend(candidate_keys.iter().cloned());
    }

    if to_upload_keys.is_empty() {
        return Ok(0);
    }

    // 按 tid 分组打包批量上传
    let mut by_tid: BTreeMap<String, Vec<LocalBankQuestion>> = BTreeMap::new();
    for k in &to_upload_keys {
        if let Some(q) = bank.get(k) {
            by_tid.entry(q.tid.clone()).or_default().push(q.clone());
        }
    }

    let mut uploaded_count = 0;
    let mut failures: Vec<String> = Vec::new();
    for (t, qs) in by_tid {
        match upload_question_group(qa_db, server_url, api_key, &t, &qs, service).await {
            Ok(count) => uploaded_count += count,
            Err(error) => {
                let error = error.into_message();
                log::warn!("{error}");
                if let Some(svc) = service {
                    svc.log_debug("bank", format!("{error}"));
                }
                failures.push(error);
            }
        }
    }

    // 全部题组都失败时把错误抛给调用方，避免同步按钮继续提示「已保持最新」。
    if uploaded_count == 0 && !failures.is_empty() {
        return Err(failures.join("; "));
    }
    Ok(uploaded_count)
}

/// 一组题目的上传失败原因。服务端明确拒绝时可以逐题重试，网络失败则整组重试没有意义。
enum GroupUploadError {
    Rejected(String),
    Transport(String),
}

impl GroupUploadError {
    fn into_message(self) -> String {
        match self {
            Self::Rejected(message) | Self::Transport(message) => message,
        }
    }
}

/// 上传单个题组；成功时把响应回写本地并返回标记为已上传的题目数。
async fn upload_local_question_group(
    qa_db: &super::db::QaDatabase,
    server_url: &str,
    api_key: Option<&str>,
    tid: &str,
    qs: &[LocalBankQuestion],
    service: Option<&crate::uooc::Service>,
) -> Result<usize, GroupUploadError> {
    let first_cid = qs
        .first()
        .and_then(|q| (!q.cid.trim().is_empty()).then(|| q.cid.clone()));
    let first_course_name = qs.first().and_then(|q| q.course_name.clone());
    let mut ctx = UploadContext::new();
    let upload_questions: Vec<QaUploadQuestion> = qs
        .iter()
        .map(|q| build_upload_question_from_local_bank(q, &mut ctx))
        .collect();
    let upload_payload = QaBatchUploadPayload {
        tid: tid.to_string(),
        cid: first_cid,
        task_name: None,
        course_name: first_course_name,
        questions: upload_questions,
        images: ctx.into_images(),
    };

    let res = upload_batch(server_url, api_key, &upload_payload, service)
        .await
        .map_err(|error| GroupUploadError::Transport(format!("上传题组 {tid} 失败: {error}")))?;
    if !res.ok {
        return Err(GroupUploadError::Rejected(format!(
            "上传题组 {tid} 被服务端拒绝: {}",
            res.error.as_deref().unwrap_or("未知错误")
        )));
    }
    // 优先用响应里的正式 pic_id 回写题目文本与图片缓存；
    // 响应缺少某些题目时仍标记上传成功，保留本地 temp 引用。
    let qids: Vec<String> = qs.iter().map(|q| q.question_id.clone()).collect();
    Ok(apply_upload_response_to_bank(qa_db, tid, &res, &qids).await)
}

/// 上传一个题组；整组被服务端拒绝（通常是个别题目不合法）时逐题重试，
/// 让坏记录只影响它自己，不会把整组永远卡在待上传。
async fn upload_question_group(
    qa_db: &super::db::QaDatabase,
    server_url: &str,
    api_key: Option<&str>,
    tid: &str,
    qs: &[LocalBankQuestion],
    service: Option<&crate::uooc::Service>,
) -> Result<usize, GroupUploadError> {
    match upload_local_question_group(qa_db, server_url, api_key, tid, qs, service).await {
        Err(GroupUploadError::Rejected(group_error)) if qs.len() > 1 => {
            log::warn!("{group_error}，改为逐题重试");
            let mut uploaded = 0;
            let mut failed = 0;
            let mut first_error = None;
            for question in qs {
                let single = std::slice::from_ref(question);
                match upload_local_question_group(qa_db, server_url, api_key, tid, single, service)
                    .await
                {
                    Ok(count) => uploaded += count,
                    Err(error) => {
                        failed += 1;
                        let message = error.into_message();
                        log::warn!("{message}");
                        first_error.get_or_insert(message);
                    }
                }
            }
            if failed == qs.len() {
                Err(GroupUploadError::Rejected(
                    first_error.unwrap_or(group_error),
                ))
            } else {
                Ok(uploaded)
            }
        }
        other => other,
    }
}

/// 补传本地题库中尚未确认上传（`uploaded == false`）的题目。
///
/// 与 `sync_missing_to_server` 不同，这里不调用 `/automation/match`：本地标记本身
/// 就是「需要重传」的依据。用于定时任务清理历史遗留的未上传记录——例如某次上传
/// 失败后一直停在 `uploaded = false`、又因为题组已有答案而永远不再被重建的题目。
/// 没有题干的坏记录直接跳过，避免整批被服务端拒绝。
pub async fn upload_pending_questions(
    qa_db: &super::db::QaDatabase,
    server_url: &str,
    api_key: Option<&str>,
    service: Option<&crate::uooc::Service>,
) -> Result<usize, String> {
    let bank = qa_db.load_all_bank_questions().await?;
    let mut by_tid: BTreeMap<String, Vec<LocalBankQuestion>> = BTreeMap::new();
    for (_, q) in bank {
        if q.uploaded || q.tid.trim().is_empty() {
            continue;
        }
        if q.stem.as_deref().is_none_or(|stem| stem.trim().is_empty()) {
            continue;
        }
        by_tid.entry(q.tid.clone()).or_default().push(q);
    }

    let mut uploaded_count = 0;
    let mut failures: Vec<String> = Vec::new();
    for (tid, qs) in by_tid {
        match upload_question_group(qa_db, server_url, api_key, &tid, &qs, service).await {
            Ok(count) => uploaded_count += count,
            Err(error) => {
                let error = error.into_message();
                log::warn!("{error}");
                if let Some(svc) = service {
                    svc.log_debug("bank", format!("{error}"));
                }
                failures.push(error);
            }
        }
    }

    if uploaded_count == 0 && !failures.is_empty() {
        return Err(failures.join("; "));
    }
    Ok(uploaded_count)
}

/// 轻量增量同步：只把某个题组中「已解析出标准答案」的题目强制上传，覆盖服务端
/// 陈旧的「无答案」记录；无答案的题目/题组完全不上传，避免清空服务端已有答案。
/// 只读取该 tid 的本地题库，不加载整库、不拉取课程向量。
pub async fn upload_answered_questions_for_tid(
    qa_db: &super::db::QaDatabase,
    server_url: &str,
    api_key: Option<&str>,
    cid: &str,
    tid: &str,
    service: Option<&crate::uooc::Service>,
) -> Result<usize, String> {
    let questions = qa_db.load_bank_questions_for_tid(tid).await?;
    let answered: Vec<LocalBankQuestion> = questions
        .into_iter()
        .filter(|q| !q.correct_answers.is_empty())
        .collect();
    if answered.is_empty() {
        return Ok(0);
    }
    let mut ctx = UploadContext::new();
    let upload_questions: Vec<QaUploadQuestion> = answered
        .iter()
        .map(|q| build_upload_question_from_local_bank(q, &mut ctx))
        .collect();
    let payload = QaBatchUploadPayload {
        tid: tid.to_string(),
        cid: Some(cid.to_string()),
        task_name: answered.first().and_then(|q| q.task_name.clone()),
        course_name: answered.first().and_then(|q| q.course_name.clone()),
        questions: upload_questions,
        images: ctx.into_images(),
    };
    match upload_batch(server_url, api_key, &payload, service).await {
        Ok(res) if res.ok => {
            let qids: Vec<String> = answered.iter().map(|q| q.question_id.clone()).collect();
            Ok(apply_upload_response_to_bank(qa_db, tid, &res, &qids).await)
        }
        Ok(_) => Ok(0),
        Err(error) => Err(error),
    }
}

/// 手动全量上传本地题库的所有题目至服务端，按 (cid, tid) 分组打包提交
pub async fn upload_all_local_bank(
    qa_db: &super::db::QaDatabase,
    server_url: &str,
    api_key: Option<&str>,
    service: Option<&crate::uooc::Service>,
) -> Result<usize, String> {
    let bank = qa_db.load_all_bank_questions().await?;
    if bank.is_empty() {
        return Ok(0);
    }

    let mut grouped: BTreeMap<(String, String), Vec<LocalBankQuestion>> = BTreeMap::new();
    for (_, q) in bank.iter() {
        grouped
            .entry((q.cid.clone(), q.tid.clone()))
            .or_default()
            .push(q.clone());
    }

    let mut total_uploaded = 0;
    for ((cid, tid), questions) in grouped {
        let first_course_name = questions.first().and_then(|q| q.course_name.clone());
        let mut ctx = UploadContext::new();
        let upload_questions: Vec<QaUploadQuestion> = questions
            .iter()
            .map(|q| build_upload_question_from_local_bank(q, &mut ctx))
            .collect();

        let payload = QaBatchUploadPayload {
            tid: tid.clone(),
            cid: Some(cid),
            task_name: None,
            course_name: first_course_name,
            questions: upload_questions,
            images: ctx.into_images(),
        };

        let res = upload_batch(server_url, api_key, &payload, service)
            .await
            .map_err(|e| format!("全量上传任务 {tid} 失败: {e}"))?;

        if res.ok {
            let qids: Vec<String> = questions.iter().map(|q| q.question_id.clone()).collect();
            total_uploaded += apply_upload_response_to_bank(qa_db, &tid, &res, &qids).await;
        }
    }

    Ok(total_uploaded)
}

/// 把上传响应中的正式题目文本与图片库映射回写到本地题库。
///
/// 服务端会把 `temp_pic_id` 改写成正式 `pic_id`，这里用响应覆盖本地文本，
/// 并把图片缓存从 `temp_pic_id → URL` 更新为 `pic_id → URL`。
/// 返回成功回写的题目数量；响应不含 `questions` 时返回 0，由调用方退回只标记 uploaded。
pub async fn apply_upload_response_to_bank(
    qa_db: &super::db::QaDatabase,
    tid: &str,
    response: &QaBatchUploadResponse,
    expected_question_ids: &[String],
) -> usize {
    let pic_urls: std::collections::HashMap<&str, &str> = response
        .images
        .iter()
        .map(|image| (image.pic_id.as_str(), image.url.as_str()))
        .collect();
    let mut applied = 0;
    let mut applied_ids = std::collections::HashSet::new();
    for question in &response.questions {
        let Some(question_id) = question.question_id.as_deref() else {
            continue;
        };
        applied_ids.insert(question_id.to_string());
        let stem = question.stem.clone().unwrap_or_default();
        let options: Option<Vec<QaUploadOption>> = question.options.as_ref().map(|opts| {
            opts.iter()
                .map(|opt| QaUploadOption {
                    id: opt.id.clone(),
                    text: opt.text.clone(),
                })
                .collect()
        });
        let mut refs = super::richtext::referenced_pic_ids(&stem);
        if let Some(opts) = &options {
            for opt in opts {
                refs.extend(super::richtext::referenced_pic_ids(&opt.text));
            }
        }
        refs.sort();
        refs.dedup();
        let images: Vec<BankImage> = refs
            .iter()
            .filter_map(|pic_id| {
                pic_urls.get(pic_id.as_str()).map(|url| BankImage {
                    pic_id: pic_id.clone(),
                    url: url.to_string(),
                })
            })
            .collect();
        // 引用没有全部命中映射时保留旧缓存，避免把图片 URL 清空。
        let images_opt = if refs.is_empty() || images.len() == refs.len() {
            Some(images)
        } else {
            None
        };
        match qa_db
            .apply_uploaded_question(
                tid,
                question_id,
                question.question_type.as_deref(),
                &stem,
                options.as_deref(),
                images_opt.as_deref(),
            )
            .await
        {
            Ok(true) => applied += 1,
            Ok(false) => {}
            Err(error) => {
                log::warn!("回写上传题目失败 [{question_id}]: {error}");
            }
        }
    }

    // 服务端没有返回某些题目的正式文本（旧版本/部分成功）时，仍标记上传成功，
    // 保留本地 temp_pic_id 引用；后续重传会自动重新映射。
    let missing: Vec<String> = expected_question_ids
        .iter()
        .filter(|question_id| !applied_ids.contains(*question_id))
        .cloned()
        .collect();
    if !missing.is_empty() {
        let _ = qa_db.mark_questions_uploaded(&missing).await;
        applied += missing.len();
    }
    applied
}

/// 解析 UOOC 官方 /exam/getTaskPaper 接口返回的标准无混淆题单（含全局真实单题 ID、选项和答案）
pub fn parse_task_paper(raw: &[u8]) -> Option<(Vec<Question>, Answers)> {
    let val: serde_json::Value = serde_json::from_slice(raw).ok()?;
    parse_task_paper_json(&val)
}

pub fn parse_task_paper_json(val: &serde_json::Value) -> Option<(Vec<Question>, Answers)> {
    let list = val["data"]["questions"]
        .as_array()
        .or_else(|| val["questions"].as_array())
        .or_else(|| val["data"].as_array())?;

    let mut questions = Vec::new();
    let mut answers = BTreeMap::new();

    for (index, item) in list.iter().enumerate() {
        let qid = item["id"]
            .as_i64()
            .map(|n| n.to_string())
            .or_else(|| item["id"].as_str().map(str::to_string))
            .or_else(|| item["question_id"].as_i64().map(|n| n.to_string()))
            .or_else(|| item["question_id"].as_str().map(str::to_string))
            .unwrap_or_else(|| format!("{index}"));

        let stem = item["question"]
            .as_str()
            .or_else(|| item["stem"].as_str())
            .or_else(|| item["title"].as_str())
            .or_else(|| item["content"].as_str())
            .unwrap_or_default()
            .to_string();

        let type_num = item["type"].as_i64().or_else(|| item["type"].as_str().and_then(|s| s.parse().ok()));
        let type_str = item["type"].as_str().unwrap_or("");
        let kind = match (type_str, type_num) {
            ("11", _) | (_, Some(11)) | ("multiple", _) => Kind::Multiple,
            ("20", _) | (_, Some(20)) | ("judge", _) => Kind::Single,
            ("30", _) | (_, Some(30)) | ("text", _) => Kind::Text,
            ("40" | "50" | "essay" | "short_answer" | "subjective", _) | (_, Some(40..=100)) => {
                Kind::Subjective
            }
            _ => {
                let has_options = item["options_app"]
                    .as_array()
                    .or_else(|| item["options"].as_array())
                    .is_some_and(|arr| !arr.is_empty());
                let blanks = item["blanks"].as_u64().unwrap_or(0);
                if !has_options && blanks == 0 {
                    Kind::Subjective
                } else if blanks > 0 {
                    Kind::Text
                } else {
                    Kind::Single
                }
            }
        };

        let mut options = Vec::new();
        if let Some(opts) = item["options_app"].as_array().or_else(|| item["options"].as_array()) {
            for (opt_idx, opt) in opts.iter().enumerate() {
                let opt_id = opt["key"]
                    .as_str()
                    .or_else(|| opt["id"].as_str())
                    .or_else(|| opt["value"].as_str().filter(|v| v.len() <= 2))
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        let letter = (b'A' + opt_idx as u8) as char;
                        letter.to_string()
                    });
                let opt_text = opt["value"]
                    .as_str()
                    .or_else(|| opt["text"].as_str())
                    .or_else(|| opt["title"].as_str())
                    .unwrap_or_default()
                    .to_string();
                options.push(OptionItem {
                    id: opt_id,
                    text: opt_text,
                });
            }
        }

        let mut correct = Vec::new();
        let ans_val = &item["answer"];
        let ans_arr = ans_val
            .as_array()
            .or_else(|| item["answers"].as_array())
            .or_else(|| item["standard_answer"].as_array());

        if let Some(arr) = ans_arr {
            for a in arr {
                if let Some(s) = a.as_str() {
                    correct.push(s.to_string());
                } else if let Some(n) = a.as_i64() {
                    correct.push(n.to_string());
                }
            }
        } else if let Some(s) = ans_val.as_str().or_else(|| item["standard_answer"].as_str()) {
            for part in s.split(|c| c == ',' || c == '，' || c == '、' || c == ' ') {
                let trimmed = part.trim();
                if !trimmed.is_empty() {
                    correct.push(trimmed.to_string());
                }
            }
        }

        // 防选项乱序处理：若答案包含字母标签，将其解析提取为对应的选项文本内容
        let text_answers: Vec<String> = correct
            .iter()
            .map(|ans_key| {
                if let Some(opt) = options.iter().find(|o| o.id.eq_ignore_ascii_case(ans_key)) {
                    if !opt.text.trim().is_empty() {
                        return opt.text.trim().to_string();
                    }
                }
                ans_key.clone()
            })
            .collect();

        if !text_answers.is_empty() {
            answers.insert(qid.clone(), text_answers);
        }

        questions.push(Question {
            id: qid,
            text: stem,
            kind,
            options,
            blanks: 0,
            images: Vec::new(),
            // 保留官网原始题型代码，供提交时精确区分 type 40/50 的 read 标记。
            question_type_code: item["type"]
                .as_str()
                .map(str::to_string)
                .or_else(|| item["type"].as_i64().map(|n| n.to_string())),
        });
    }

    if questions.is_empty() {
        None
    } else {
        Some((questions, answers))
    }
}

/// 将 DOM 解析的题目（携带表单提交 binding）与 getTaskPaper 解析的真实题单对齐
/// 从而将 DOM 题目 ID 规范化为真实单题数字 ID，同时纯净化题干与选项文本
/// 把题目与选项中的原始 HTML（尤其是 `<img>`）规范化为 Markdown 富文本。
/// 用于 `/exam/view`、`/exam/getTaskPaper` 等返回富 HTML 的来源。
pub fn normalize_question_rich_text(questions: &mut [Question], base: &str) {
    for question in questions {
        question.text = super::richtext::html_images_to_markdown(&question.text, Some(base));
        for option in &mut question.options {
            option.text = super::richtext::html_images_to_markdown(&option.text, Some(base));
        }
    }
}

pub fn align_paper_with_task_paper(
    paper_questions: &mut [Question],
    task_paper_questions: &[Question],
) {
    if paper_questions.is_empty() || task_paper_questions.is_empty() {
        return;
    }

    let mut used_tp_indices = std::collections::HashSet::new();
    let total_dom = paper_questions.len();
    let total_tp = task_paper_questions.len();

    for dom_q in paper_questions.iter_mut() {
        let dom_norm = normalize_stem(&dom_q.text);

        // 1. 尝试通过题干匹配
        let mut matched_idx = None;
        for (tp_idx, tp_q) in task_paper_questions.iter().enumerate() {
            if used_tp_indices.contains(&tp_idx) {
                continue;
            }
            let tp_norm = normalize_stem(&tp_q.text);
            if tp_norm == dom_norm
                || (!tp_norm.is_empty() && (dom_norm.contains(&tp_norm) || tp_norm.contains(&dom_norm)))
            {
                matched_idx = Some(tp_idx);
                break;
            }
        }

        // 2. 如果未通过题干匹配上，且题目数量相同，使用未使用的同位置索引
        if matched_idx.is_none() && total_dom == total_tp {
            for (tp_idx, _) in task_paper_questions.iter().enumerate() {
                if !used_tp_indices.contains(&tp_idx) {
                    matched_idx = Some(tp_idx);
                    break;
                }
            }
        }

        if let Some(tp_idx) = matched_idx {
            used_tp_indices.insert(tp_idx);
            let tp_q = &task_paper_questions[tp_idx];

            // 更新为全局真实单题数字 ID
            dom_q.id = tp_q.id.clone();
            // 保留官方题型码：exam_data_fields 依赖它精确判断问答题（type 50）的 read 标记，
            // 不拷贝会退化成启发式判断。
            if tp_q.question_type_code.is_some() {
                dom_q.question_type_code = tp_q.question_type_code.clone();
            }

            // 若 tp_q 拥有纯净题干，补充题干；但 DOM 题干已含图片时不能覆盖，
            // 否则 Markdown 图片引用会丢失（getTaskPaper 只提供纯文本）。
            if !tp_q.text.is_empty() && !has_markdown_images(&dom_q.text) {
                dom_q.text = tp_q.text.clone();
            }

            // 更新选项文本：通过 ID 或相对顺序把纯净文本对齐进 DOM 选项
            for dom_opt in dom_q.options.iter_mut() {
                if let Some(tp_opt) = tp_q.options.iter().find(|o| o.id.eq_ignore_ascii_case(&dom_opt.id)) {
                    if !tp_opt.text.is_empty() && !has_markdown_images(&dom_opt.text) {
                        dom_opt.text = tp_opt.text.clone();
                    }
                }
            }
        }
    }
}

fn parse_score_val(val: &serde_json::Value) -> Option<f64> {
    if let Some(n) = val.as_f64() {
        Some(n)
    } else if let Some(s) = val.as_str() {
        s.trim().parse::<f64>().ok()
    } else {
        None
    }
}

fn parse_string_list(val: &serde_json::Value) -> Vec<String> {
    let mut list = Vec::new();
    if let Some(arr) = val.as_array() {
        for a in arr {
            if let Some(s) = a.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    list.push(trimmed.to_string());
                }
            } else if let Some(n) = a.as_i64() {
                list.push(n.to_string());
            }
        }
    } else if let Some(s) = val.as_str() {
        for part in s.split(|c| c == ',' || c == '，' || c == '、' || c == ' ' || c == ';') {
            let trimmed = part.trim().trim_matches(|c: char| !c.is_alphanumeric());
            if !trimmed.is_empty() {
                list.push(trimmed.to_string());
            }
        }
    }
    list
}

/// 解析 /exam/view 返回的已提交测验详细数据（支持传入最后一次提交快照，兼容学生作答为空的情况）
pub fn parse_exam_view_details_with_submitted(
    raw: &[u8],
    submitted: Option<&SubmittedPaperRecord>,
) -> Option<ExamViewDetails> {
    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(raw) {
        if let Some(details) = parse_exam_view_json_details_with_submitted(&val, submitted) {
            return Some(details);
        }
        if let Some((questions, answers)) = parse_task_paper_json(&val) {
            if !questions.is_empty() {
                return Some(ExamViewDetails {
                    questions,
                    answers,
                    reviews: Vec::new(),
                    student_answers: BTreeMap::new(),
                    wrong_answers: BTreeMap::new(),
                    total_score: None,
                    grade_score: None,
                    task_title: None,
                    question_results: BTreeMap::new(),
                });
            }
        }
    }

    if let Ok(html_str) = String::from_utf8(raw.to_vec()) {
        if html_str.contains('<') {
            if let Some((questions, answers)) = parse_exam_view_html(&html_str) {
                return Some(ExamViewDetails {
                    questions,
                    answers,
                    reviews: Vec::new(),
                    student_answers: BTreeMap::new(),
                    wrong_answers: BTreeMap::new(),
                    total_score: None,
                    grade_score: None,
                    task_title: None,
                    question_results: BTreeMap::new(),
                });
            }
        }
    }

    None
}

/// 解析 /exam/view 返回的已提交测验详细数据（支持 JSON 和 HTML 两种形态）
#[cfg(test)]
pub fn parse_exam_view_details(raw: &[u8]) -> Option<ExamViewDetails> {
    parse_exam_view_details_with_submitted(raw, None)
}

/// 解析 /exam/view 返回的已提交测验数据（支持 JSON 和 HTML 两种形态）
#[cfg(test)]
pub fn parse_exam_view(raw: &[u8]) -> Option<(Vec<Question>, Answers)> {
    parse_exam_view_details(raw).map(|d| (d.questions, d.answers))
}

pub fn parse_exam_view_json_details_with_submitted(
    val: &serde_json::Value,
    submitted: Option<&SubmittedPaperRecord>,
) -> Option<ExamViewDetails> {
    let empty = Vec::new();
    let list = val["data"]["questions"]
        .as_array()
        .or_else(|| val["questions"].as_array())
        .or_else(|| val["data"]["list"].as_array())
        .or_else(|| val["data"]["paper"]["questions"].as_array())
        .or_else(|| val["data"]["paper"]["question_list"].as_array())
        .or_else(|| val["paper"]["questions"].as_array())
        .or_else(|| val["data"].as_array())
        .unwrap_or(&empty);

    let mut questions = Vec::new();
    let mut answers = BTreeMap::new();
    let mut reviews = Vec::new();
    let mut student_answers = BTreeMap::new();
    let mut wrong_answers = BTreeMap::new();
    let mut question_results: BTreeMap<String, QuestionOutcome> = BTreeMap::new();
    let mut total_earned_score = 0.0;
    let mut total_max_score = 0.0;
    let mut has_any_grade_score = false;
    let mut has_any_max_score = false;

    // 检查整卷得分：task.score / grade_score 是「得分」，并非满分；
    // 满分优先取 task 上的 total_score / full_score / score_total，
    // 否则在至少一道题带分数时按逐题 score/total_score 求和。
    let task_total_score_val = parse_score_val(&val["data"]["task"]["score"])
        .or_else(|| parse_score_val(&val["task"]["score"]));
    let task_earned_score = task_total_score_val.or_else(|| {
        parse_score_val(&val["data"]["task"]["grade_score"])
            .or_else(|| parse_score_val(&val["task"]["grade_score"]))
    });
    let paper_full_score = parse_score_val(&val["data"]["task"]["total_score"])
        .or_else(|| parse_score_val(&val["task"]["total_score"]))
        .or_else(|| parse_score_val(&val["data"]["task"]["full_score"]))
        .or_else(|| parse_score_val(&val["task"]["full_score"]))
        .or_else(|| parse_score_val(&val["data"]["task"]["score_total"]))
        .or_else(|| parse_score_val(&val["task"]["score_total"]))
        .or_else(|| {
            // task 上没有满分字段时，按逐题 score/total_score 求和（至少一题有数值分数才采用）。
            let mut sum = 0.0;
            let mut any = false;
            for item in list {
                if let Some(score) = parse_score_val(&item["score"])
                    .or_else(|| parse_score_val(&item["total_score"]))
                    .or_else(|| parse_score_val(&item["totalScore"]))
                {
                    sum += score;
                    any = true;
                }
            }
            if any { Some(sum) } else { None }
        });

    // None 表示中间分或信息不足：此时不靠整卷分数猜逐题对错，避免污染题库。
    // 仅当满分完全缺失时，兼容旧接口「得分 >= 100 即满分」的行为。
    let whole_paper_verdict = match (task_earned_score, paper_full_score) {
        (Some(e), Some(f)) if f > 0.0 => {
            if e >= f - 1e-4 {
                Some(true)
            } else if e <= 1e-4 {
                Some(false)
            } else {
                None
            }
        }
        (Some(e), None) => {
            if e >= 100.0 - 1e-4 {
                Some(true)
            } else if e <= 1e-4 {
                Some(false)
            } else {
                None
            }
        }
        _ => None,
    };
    // 官网仅返回整卷成绩时，只有满分才能把最后一次交卷快照作为标准答案。
    if list.is_empty() {
        let sub = submitted.filter(|s| !s.questions.is_empty() && whole_paper_verdict == Some(true))?;
        return Some(ExamViewDetails {
            questions: sub.questions.clone(),
            answers: extract_answers_content(&sub.answers, &sub.questions),
            student_answers: sub.answers.clone(),
            total_score: paper_full_score,
            grade_score: task_earned_score,
            task_title: sub.task_title.clone(),
            ..Default::default()
        });
    }
    // 整卷得分与满分都已知、但既非满分也非零分：中间分，禁止据此判断逐题对错。
    let mid_score_paper = task_earned_score.is_some()
        && paper_full_score.is_some_and(|f| f > 0.0)
        && whole_paper_verdict.is_none();

    for (index, item) in list.iter().enumerate() {
        let qid = item["id"]
            .as_i64()
            .map(|n| n.to_string())
            .or_else(|| item["id"].as_str().map(str::to_string))
            .or_else(|| item["question_id"].as_i64().map(|n| n.to_string()))
            .or_else(|| item["question_id"].as_str().map(str::to_string))
            .unwrap_or_else(|| format!("q{index}"));

        let stem = item["question"]
            .as_str()
            .or_else(|| item["stem"].as_str())
            .or_else(|| item["title"].as_str())
            .or_else(|| item["content"].as_str())
            .unwrap_or_default()
            .to_string();

        let type_str = item["type"]
            .as_str()
            .or_else(|| item["question_type"].as_str())
            .unwrap_or("");
        let type_int = item["type"].as_i64();
        let kind = match (type_str, type_int) {
            ("11", _) | (_, Some(11)) | ("multiple", _) => Kind::Multiple,
            ("20", _) | (_, Some(20)) | ("judge", _) => Kind::Single,
            ("30", _) | (_, Some(30)) | ("text", _) => Kind::Text,
            ("40" | "50" | "essay" | "short_answer" | "subjective", _) | (_, Some(40..=100)) => {
                Kind::Subjective
            }
            _ => {
                if let Some(text) = item["type_text"].as_str() {
                    if text.contains("多选") {
                        Kind::Multiple
                    } else if text.contains("填空") {
                        Kind::Text
                    } else if text.contains("问答")
                        || text.contains("简答")
                        || text.contains("论述")
                        || text.contains("主观")
                    {
                        Kind::Subjective
                    } else {
                        Kind::Single
                    }
                } else {
                    Kind::Single
                }
            }
        };

        let mut options = Vec::new();
        if let Some(opts) = item["options_app"].as_array() {
            for (opt_idx, opt) in opts.iter().enumerate() {
                let opt_id = opt["key"]
                    .as_str()
                    .or_else(|| opt["id"].as_str())
                    .or_else(|| opt["value"].as_str().filter(|v| v.len() <= 2))
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| {
                        let letter = (b'A' + opt_idx as u8) as char;
                        letter.to_string()
                    });
                let opt_text = opt["value"]
                    .as_str()
                    .or_else(|| opt["text"].as_str())
                    .or_else(|| opt["title"].as_str())
                    .or_else(|| opt["content"].as_str())
                    .unwrap_or_default()
                    .to_string();
                options.push(OptionItem {
                    id: opt_id,
                    text: opt_text,
                });
            }
        } else if let Some(opts) = item["options"].as_array() {
            for (opt_idx, opt) in opts.iter().enumerate() {
                let opt_id = opt["key"]
                    .as_str()
                    .or_else(|| opt["id"].as_str())
                    .or_else(|| opt["value"].as_str().filter(|v| v.len() <= 2))
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| {
                        let letter = (b'A' + opt_idx as u8) as char;
                        letter.to_string()
                    });
                let opt_text = opt["value"]
                    .as_str()
                    .or_else(|| opt["text"].as_str())
                    .or_else(|| opt["title"].as_str())
                    .or_else(|| opt["content"].as_str())
                    .unwrap_or_default()
                    .to_string();
                options.push(OptionItem {
                    id: opt_id,
                    text: opt_text,
                });
            }
        } else if let Some(map) = item["options"].as_object() {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by_key(|(k, _)| (*k).clone());
            for (opt_key, opt_val) in entries {
                let opt_text = opt_val
                    .as_str()
                    .or_else(|| opt_val["value"].as_str())
                    .or_else(|| opt_val["text"].as_str())
                    .unwrap_or_default()
                    .to_string();
                options.push(OptionItem {
                    id: opt_key.clone(),
                    text: opt_text,
                });
            }
        }

        // 1. 标准答案（若不公开，通常为空数组 []）
        let std_answers = parse_string_list(&item["answer"])
            .into_iter()
            .chain(parse_string_list(&item["answers"]))
            .chain(parse_string_list(&item["standard_answer"]))
            .chain(parse_string_list(&item["standardAnswer"]))
            .chain(parse_string_list(&item["right_answer"]))
            .chain(parse_string_list(&item["rightAnswer"]))
            .chain(parse_string_list(&item["correct_answers"]))
            .chain(parse_string_list(&item["correct_answer"]))
            .collect::<Vec<_>>();
        let has_explicit_std = !std_answers.is_empty();

        // 2. 学生作答选项
        let mut student_ans = parse_string_list(&item["student_answer"])
            .into_iter()
            .chain(parse_string_list(&item["user_answer"]))
            .chain(parse_string_list(&item["userAnswer"]))
            .chain(parse_string_list(&item["user_answers"]))
            .chain(parse_string_list(&item["my_answer"]))
            .chain(parse_string_list(&item["myAnswer"]))
            .chain(parse_string_list(&item["submit_answer"]))
            .collect::<Vec<_>>();

        // 核心支持：若接口返回 student_answer: []，尝试从持久化的最后一次提交快照中回填
        if student_ans.is_empty() {
            if let Some(sub) = submitted {
                let matched_sub_q = sub.questions.iter().find(|sq| sq.id == qid).or_else(|| {
                    let item_norm = normalize_stem(&stem);
                    sub.questions.iter().find(|sq| {
                        let sq_norm = normalize_stem(&sq.text);
                        !sq_norm.is_empty() && (sq_norm == item_norm || sq_norm.contains(&item_norm) || item_norm.contains(&sq_norm))
                    })
                }).or_else(|| {
                    if sub.questions.len() == list.len() {
                        sub.questions.get(index)
                    } else {
                        None
                    }
                });

                if let Some(sq) = matched_sub_q {
                    if let Some(sub_vals) = sub.answers.get(&sq.id) {
                        student_ans = map_answers_to_option_ids(sub_vals, &options);
                    }
                }
            }
        }

        // 3. 评分解析 (grade_score 为得分，score 为本题满分)
        let grade_score = parse_score_val(&item["grade_score"])
            .or_else(|| parse_score_val(&item["gradeScore"]))
            .or_else(|| parse_score_val(&item["user_score"]))
            .or_else(|| parse_score_val(&item["userScore"]));

        let question_total_score = parse_score_val(&item["score"])
            .or_else(|| parse_score_val(&item["total_score"]))
            .or_else(|| parse_score_val(&item["totalScore"]));

        if let Some(gs) = grade_score {
            total_earned_score += gs;
            has_any_grade_score = true;
        }
        if let Some(ts) = question_total_score {
            total_max_score += ts;
            has_any_max_score = true;
        }

        // None 表示中间分且缺少逐题依据：既不写正确答案，也不写错误答案。
        let is_student_correct = match (grade_score, question_total_score) {
            (Some(grade), Some(total)) => Some(if total > 0.0 {
                grade >= total - 1e-4
            } else {
                grade > 0.0
            }),
            (Some(grade), None) => Some(if grade <= 0.0 {
                false
            } else {
                item["is_right"]
                    .as_bool()
                    .or_else(|| item["is_right"].as_i64().map(|n| n != 0))
                    .or_else(|| item["is_correct"].as_bool())
                    .unwrap_or(true)
            }),
            (None, _) => {
                let item_flag = item["is_right"]
                    .as_bool()
                    .or_else(|| item["is_right"].as_i64().map(|n| n != 0))
                    .or_else(|| item["is_right"].as_str().map(|s| s == "1" || s.eq_ignore_ascii_case("true")))
                    .or_else(|| item["is_correct"].as_bool())
                    .or_else(|| item["is_correct"].as_i64().map(|n| n != 0));
                if let Some(verdict) = whole_paper_verdict {
                    // 整卷满分/零分结论优先：不依赖题目自带的正确标记。
                    Some(verdict)
                } else if let Some(flag) = item_flag {
                    // 中间分或信息不足时，只信题目自带的正确标记。
                    Some(flag)
                } else if mid_score_paper {
                    // 中间分且无逐题依据：不写正确也不写错误，避免污染题库。
                    None
                } else {
                    Some(false)
                }
            }
        };

        // 逐题判分展示数据（只服务已提交试卷的对/错展示，不参与题库构建）。
        // 仅有整卷结论时也按整卷结论标注（满分全对、零分全错），无法确定时留空。
        if let Some(correct) = is_student_correct {
            question_results.insert(
                qid.clone(),
                QuestionOutcome {
                    correct,
                    earned: grade_score,
                    total: question_total_score,
                },
            );
        }

        let mut correct = Vec::new();
        let mut wrong = Vec::new();

        if has_explicit_std {
            correct = std_answers;
        } else if is_student_correct == Some(true) && !student_ans.is_empty() {
            // 得满分时，用户的选择即为标准答案
            correct = student_ans.clone();
        } else if is_student_correct == Some(false) && !student_ans.is_empty() {
            // 判错（含整卷零分）：用户所选选项被判定为错误答案，绝不能录入标准答案！
            // is_student_correct == None（中间分无逐题依据）时不进入此分支，不写对错。
            wrong = student_ans.clone();
            // 逻辑排除推导：若为判断题（2个选项）且学生作答判错，则另一个选项必然为正确答案！
            let is_judge = kind == Kind::Single && options.len() == 2;
            if is_judge && wrong.len() == 1 {
                let wrong_key = &wrong[0];
                if let Some(deduced) = options.iter().find(|o| !o.id.eq_ignore_ascii_case(wrong_key) && o.text.trim() != wrong_key.trim()) {
                    correct = vec![deduced.id.clone()];
                    reviews.push(Review {
                        question_id: qid.clone(),
                        answers: vec![deduced.id.clone()],
                        probabilities: Default::default(),
                        message: "题库已排除错误选项，自动推导出唯一正确答案".into(),
                    });
                    // 已确定标准答案后，淘汰排除项
                    wrong.clear();
                }
            }
        }

        // 确定标准答案后淘汰排除答案
        if !correct.is_empty() {
            wrong.clear();
        }

        if !wrong.is_empty() {
            let wrong_label = wrong
                .iter()
                .map(|k| {
                    if let Some(opt) = options.iter().find(|o| o.id.eq_ignore_ascii_case(k)) {
                        let clean = strip_html_tags(&opt.text);
                        if !clean.trim().is_empty() {
                            format!("{k} ({})", clean.trim())
                        } else {
                            k.clone()
                        }
                    } else {
                        k.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join("、");
            reviews.push(Review {
                question_id: qid.clone(),
                answers: wrong.clone(),
                probabilities: Default::default(),
                message: format!("作答未得分，已排除错误选项：{wrong_label}"),
            });
            wrong_answers.insert(qid.clone(), wrong);
        }

        if !student_ans.is_empty() {
            student_answers.insert(qid.clone(), student_ans);
        }

        // 提取文本答案以对冲乱序
        let text_answers: Vec<String> = correct
            .iter()
            .map(|ans_key| {
                if let Some(opt) = options.iter().find(|o| o.id.eq_ignore_ascii_case(ans_key)) {
                    let clean = strip_html_tags(&opt.text);
                    if !clean.trim().is_empty() {
                        return clean.trim().to_string();
                    }
                }
                ans_key.clone()
            })
            .collect();

        if !text_answers.is_empty() {
            answers.insert(qid.clone(), text_answers);
        }

        questions.push(Question {
            id: qid,
            text: stem,
            kind,
            options,
            blanks: 0,
            images: Vec::new(),
            // DOM 题单没有官网题型代码，read 标记走启发式兜底。
            question_type_code: None,
        });
    }

    if questions.is_empty() {
        return None;
    }

    let task_title = val["data"]["task"]["name"]
        .as_str()
        .or_else(|| val["task"]["name"].as_str())
        .map(str::to_string);

    let task_grade_score = task_earned_score
        .or_else(|| if has_any_grade_score { Some(total_earned_score) } else { None });

    // 与整卷判定使用同一份满分数据：显式满分优先，其次逐题满分求和。
    let final_total_score = paper_full_score
        .or_else(|| if has_any_max_score { Some(total_max_score) } else { None });

    Some(ExamViewDetails {
        questions,
        answers,
        reviews,
        student_answers,
        wrong_answers,
        total_score: final_total_score,
        grade_score: task_grade_score,
        task_title,
        question_results,
    })
}

fn parse_exam_view_html(html: &str) -> Option<(Vec<Question>, Answers)> {
    let doc = scraper::Html::parse_document(html);
    let container_sel = scraper::Selector::parse(".queContainer,.que-item,.question-item,.ti-item,.test-item").ok()?;
    let stem_sel = scraper::Selector::parse(".ti-q,.que-title,.question-title,.stem").ok()?;
    let option_sel = scraper::Selector::parse(".ti-a,label,.option,.option-item").ok()?;
    let input_sel = scraper::Selector::parse("input[type=radio],input[type=checkbox]").ok()?;
    let answer_sel = scraper::Selector::parse(".rightAnswer,.right-answer,.correct-answer,.da-an,.daan,.standard-answer,.ti-daan,.standardAnswer").ok()?;
    let user_ans_sel = scraper::Selector::parse(".userAnswer,.user-answer,.myAnswer,.my-answer").ok()?;

    let mut questions = Vec::new();
    let mut answers = BTreeMap::new();

    for (index, elem) in doc.select(&container_sel).enumerate() {
        let qid = elem
            .value()
            .attr("id")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("q{index}"));

        let stem = elem
            .select(&stem_sel)
            .next()
            .map(|e| e.text().collect::<Vec<_>>().join(" ").trim().to_string())
            .unwrap_or_default();

        let mut options = Vec::new();
        let mut has_checkbox = false;

        for (opt_idx, opt_elem) in elem.select(&option_sel).enumerate() {
            let input = opt_elem.select(&input_sel).next();
            if let Some(inp) = input {
                if inp.value().attr("type") == Some("checkbox") {
                    has_checkbox = true;
                }
            }
            let opt_id = input
                .and_then(|inp| inp.value().attr("value"))
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| {
                    let letter = (b'A' + opt_idx as u8) as char;
                    letter.to_string()
                });
            let opt_text = opt_elem.text().collect::<Vec<_>>().join(" ").trim().to_string();
            options.push(OptionItem {
                id: opt_id,
                text: opt_text,
            });
        }

        let kind = if has_checkbox {
            Kind::Multiple
        } else if !options.is_empty() {
            Kind::Single
        } else {
            Kind::Text
        };

        let mut correct = Vec::new();

        // 1. 优先从专门的标准答案标签提取
        if let Some(ans_elem) = elem.select(&answer_sel).next() {
            let ans_text = ans_elem.text().collect::<Vec<_>>().join(" ");
            extract_answer_tokens(&ans_text, &options, &mut correct);
        }

        // 2. 检查整个题干区域文本中的模式（如 "正确答案：A"、"标准答案：B"）
        if correct.is_empty() {
            let full_text = elem.text().collect::<Vec<_>>().join(" ");
            extract_answer_tokens(&full_text, &options, &mut correct);
        }

        // 3. 检查带有 class="right" / "correct" / "is-correct" / "dui" 的选项
        if correct.is_empty() {
            for opt_elem in elem.select(&option_sel) {
                let classes = opt_elem.value().classes().collect::<Vec<_>>();
                if classes.iter().any(|c| *c == "right" || *c == "correct" || *c == "is-correct" || *c == "dui") {
                    let input = opt_elem.select(&input_sel).next();
                    if let Some(val) = input.and_then(|i| i.value().attr("value")) {
                        correct.push(val.to_string());
                    }
                }
            }
        }

        // 4. 提取用户提交的答案（当题目判对或有作答记录时作为补充）
        if correct.is_empty() {
            let full_text = elem.text().collect::<Vec<_>>().join(" ");
            let is_wrong = full_text.contains("回答错误")
                || full_text.contains("得分：0")
                || full_text.contains("得分: 0")
                || full_text.contains("得分:0")
                || full_text.contains("得分0");
            let is_judged_right = !is_wrong
                && (full_text.contains("回答正确")
                    || (full_text.contains("得分") && !full_text.contains("0分"))
                    || elem.select(&scraper::Selector::parse(".icon-dui,.dui,.icon-right,.icon-check").unwrap()).next().is_some());

            if is_judged_right {
                for opt_elem in elem.select(&option_sel) {
                    let input = opt_elem.select(&input_sel).next();
                    if let Some(inp) = input {
                        if inp.value().attr("checked").is_some() {
                            if let Some(val) = inp.value().attr("value") {
                                correct.push(val.to_string());
                            }
                        }
                    }
                }
                if correct.is_empty() {
                    if let Some(user_elem) = elem.select(&user_ans_sel).next() {
                        let u_text = user_elem.text().collect::<Vec<_>>().join(" ");
                        extract_user_answer_tokens(&u_text, &options, &mut correct);
                    }
                }
            }
        }

        if !correct.is_empty() {
            // 防选项乱序处理：若答案包含字母标签，将其解析提取为对应的选项文本内容
            let text_answers: Vec<String> = correct
                .iter()
                .map(|ans_key| {
                    if let Some(opt) = options.iter().find(|o| o.id.eq_ignore_ascii_case(ans_key)) {
                        if !opt.text.trim().is_empty() {
                            return opt.text.trim().to_string();
                        }
                    }
                    ans_key.clone()
                })
                .collect();
            answers.insert(qid.clone(), text_answers);
        }

        questions.push(Question {
            id: qid,
            text: stem,
            kind,
            options,
            blanks: 0,
            images: Vec::new(),
            // DOM 题单没有官网题型代码，read 标记走启发式兜底。
            question_type_code: None,
        });
    }

    if questions.is_empty() {
        None
    } else {
        Some((questions, answers))
    }
}

fn extract_answer_tokens(text: &str, options: &[OptionItem], out: &mut Vec<String>) {
    let markers = ["正确答案", "标准答案", "参考答案", "正确选项", "判定答案", "答案"];
    for marker in &markers {
        if let Some(pos) = text.find(marker) {
            let after = &text[pos + marker.len()..];
            let cleaned = after.trim_start_matches(|c: char| c == ':' || c == '：' || c.is_whitespace() || c == '【' || c == '[' || c == '“' || c == '"');

            let end_idx = cleaned
                .find(|c: char| c == '\n' || c == '\r' || c == '；' || c == ';')
                .unwrap_or(cleaned.len().min(120));
            let segment = &cleaned[..end_idx];

            // 优先截取括号注释前的内容（如 "B (1983年)" 中的 "B"）
            let before_paren = segment.split(|c| c == '(' || c == '（').next().unwrap_or(segment).trim();
            let to_parse = if !before_paren.is_empty() { before_paren } else { segment };

            let mut extracted = Vec::new();
            for raw_word in to_parse.split(|c: char| {
                c == ',' || c == '，' || c == '、' || c == ' ' || c == '\t' || c == '；' || c == ';' || c == '/'
            }) {
                let trimmed = raw_word.trim().trim_matches(|c: char| !c.is_alphanumeric());
                if trimmed.is_empty() {
                    continue;
                }
                // 字母型选项（单选 A 或多选如 ABCD）
                if trimmed.chars().all(|c| c.is_ascii_alphabetic()) && trimmed.len() <= 6 {
                    if let Some(opt) = options.iter().find(|o| o.id.eq_ignore_ascii_case(trimmed)) {
                        if !extracted.contains(&opt.id) {
                            extracted.push(opt.id.clone());
                        }
                    } else {
                        for ch in trimmed.chars() {
                            let letter = ch.to_ascii_uppercase().to_string();
                            if let Some(opt) = options.iter().find(|o| o.id.eq_ignore_ascii_case(&letter)) {
                                if !extracted.contains(&opt.id) {
                                    extracted.push(opt.id.clone());
                                }
                            } else if !extracted.contains(&letter) {
                                extracted.push(letter);
                            }
                        }
                    }
                } else if trimmed == "正确" || trimmed == "对" || trimmed == "T" || trimmed == "true" {
                    if let Some(opt) = options.iter().find(|o| o.text.contains("正确") || o.text.contains("对")) {
                        if !extracted.contains(&opt.id) {
                            extracted.push(opt.id.clone());
                        }
                    } else if !extracted.contains(&"A".to_string()) {
                        extracted.push("A".to_string());
                    }
                } else if trimmed == "错误" || trimmed == "错" || trimmed == "F" || trimmed == "false" {
                    if let Some(opt) = options.iter().find(|o| o.text.contains("错误") || o.text.contains("错")) {
                        if !extracted.contains(&opt.id) {
                            extracted.push(opt.id.clone());
                        }
                    } else if !extracted.contains(&"B".to_string()) {
                        extracted.push("B".to_string());
                    }
                } else if let Some(opt) = options.iter().find(|o| {
                    !o.text.trim().is_empty() && (o.text.trim() == trimmed || trimmed.contains(&o.text.trim()))
                }) {
                    if !extracted.contains(&opt.id) {
                        extracted.push(opt.id.clone());
                    }
                }
            }

            if !extracted.is_empty() {
                for ans in extracted {
                    if !out.contains(&ans) {
                        out.push(ans);
                    }
                }
                return;
            }
        }
    }
}

fn extract_user_answer_tokens(text: &str, options: &[OptionItem], out: &mut Vec<String>) {
    let markers = ["我的答案", "考生答案", "学生答案", "你的答案", "所选答案"];
    for marker in &markers {
        if let Some(pos) = text.find(marker) {
            let after = &text[pos + marker.len()..];
            let cleaned = after.trim_start_matches(|c: char| c == ':' || c == '：' || c.is_whitespace() || c == '【' || c == '[');
            for word in cleaned.split(|c: char| c == ',' || c == '，' || c == '、' || c == ' ' || c == ';' || c == '\n') {
                let trimmed = word.trim().trim_matches(|c: char| !c.is_alphanumeric());
                if !trimmed.is_empty() {
                    if trimmed.chars().all(|c| c.is_ascii_alphabetic()) && trimmed.len() <= 6 {
                        if let Some(opt) = options.iter().find(|o| o.id.eq_ignore_ascii_case(trimmed)) {
                            if !out.contains(&opt.id) {
                                out.push(opt.id.clone());
                            }
                        } else {
                            for ch in trimmed.chars() {
                                let letter = ch.to_ascii_uppercase().to_string();
                                if !out.contains(&letter) {
                                    out.push(letter);
                                }
                            }
                        }
                    }
                }
            }
            if !out.is_empty() {
                return;
            }
        }
    }
}

/// 将从 /exam/view 解析出的试题答案对齐到规范的单题列表（支持按 ID、题干或顺序匹配）
pub fn align_view_answers_to_questions(
    view_questions: &[Question],
    view_answers: &Answers,
    target_questions: &[Question],
    out_answers: &mut Answers,
) {
    for (v_idx, vq) in view_questions.iter().enumerate() {
        let Some(ans_list) = view_answers.get(&vq.id) else {
            continue;
        };
        if ans_list.is_empty() {
            continue;
        }

        // 寻找 target_questions 中的对应题目：1. id 匹配 2. 题干匹配 3. 顺序索引匹配
        let v_norm = normalize_stem(&vq.text);
        let matched_tq = target_questions
            .iter()
            .find(|tq| tq.id == vq.id || tq.id.contains(&vq.id) || vq.id.contains(&tq.id))
            .or_else(|| {
                target_questions.iter().find(|tq| {
                    let t_norm = normalize_stem(&tq.text);
                    !t_norm.is_empty()
                        && (t_norm == v_norm || t_norm.contains(&v_norm) || v_norm.contains(&t_norm))
                })
            })
            .or_else(|| {
                if target_questions.len() == view_questions.len() {
                    target_questions.get(v_idx)
                } else {
                    None
                }
            });

        if let Some(tq) = matched_tq {
            let mut resolved_ans = Vec::new();
            for ans_item in ans_list {
                let ans_trim = ans_item.trim();
                // 优先看 ans_item 是否是 vq 的选项字母或文本，转换到对应选项的文本内容
                if let Some(v_opt) = vq
                    .options
                    .iter()
                    .find(|o| is_option_match(o, ans_trim))
                {
                    if !v_opt.text.trim().is_empty() {
                        resolved_ans.push(v_opt.text.trim().to_string());
                        continue;
                    }
                }
                if let Some(t_opt) = tq
                    .options
                    .iter()
                    .find(|o| is_option_match(o, ans_trim))
                {
                    if !t_opt.text.trim().is_empty() {
                        resolved_ans.push(t_opt.text.trim().to_string());
                        continue;
                    }
                }
                resolved_ans.push(ans_trim.to_string());
            }
            if !resolved_ans.is_empty() {
                out_answers.insert(tq.id.clone(), resolved_ans);
            }
        }
    }
}

/// 将从 /exam/view 解析出的详细数据（答案、排除评价、学生作答）精准对齐到目标试题列表
pub fn align_view_details_to_questions(
    view_details: &ExamViewDetails,
    target_questions: &[Question],
    out_answers: &mut Answers,
    out_reviews: &mut Vec<Review>,
    out_student_answers: &mut Answers,
) {
    align_view_answers_to_questions(
        &view_details.questions,
        &view_details.answers,
        target_questions,
        out_answers,
    );

    for (v_idx, vq) in view_details.questions.iter().enumerate() {
        let v_norm = normalize_stem(&vq.text);
        let matched_tq = target_questions
            .iter()
            .find(|tq| tq.id == vq.id || tq.id.contains(&vq.id) || vq.id.contains(&tq.id))
            .or_else(|| {
                target_questions.iter().find(|tq| {
                    let t_norm = normalize_stem(&tq.text);
                    !t_norm.is_empty()
                        && (t_norm == v_norm || t_norm.contains(&v_norm) || v_norm.contains(&t_norm))
                })
            })
            .or_else(|| {
                if target_questions.len() == view_details.questions.len() {
                    target_questions.get(v_idx)
                } else {
                    None
                }
            });

        let Some(tq) = matched_tq else { continue };

        if let Some(stu_list) = view_details.student_answers.get(&vq.id) {
            let mapped = map_answers_to_option_ids(stu_list, &tq.options);
            out_student_answers.insert(tq.id.clone(), mapped);
        }

        for rev in &view_details.reviews {
            if rev.question_id == vq.id {
                let mut aligned_rev = rev.clone();
                aligned_rev.question_id = tq.id.clone();
                aligned_rev.answers = map_answers_to_option_ids(&rev.answers, &tq.options);
                out_reviews.push(aligned_rev);
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────
// 本地题库向量缓存与向量检索 (Vector Cache & Search via Toasty SQLite)
// ─────────────────────────────────────────────────────────────

pub async fn get_vector_status(qa_db: &super::db::QaDatabase) -> EmbeddingModelStatus {
    let count = qa_db.count_embedding_questions().await.unwrap_or(0);
    EmbeddingModelStatus {
        status: if count > 0 { "ready".into() } else { "empty".into() },
        cached_count: count,
        total_dimension: EMBEDDING_DIMENSIONS,
        updated_at_ms: chrono::Utc::now().timestamp_millis(),
        message: if count > 0 {
            format!("本地已缓存 {count} 条题目向量，支持高速离线与远程向量检索")
        } else {
            "尚未下载题库向量，点击下方按钮开始下载".into()
        },
    }
}

/// 从服务端批量拉取题目并落库 SQLite 512 维特征向量
pub async fn download_qa_vectors(
    qa_db: &super::db::QaDatabase,
    server_url: &str,
    api_key: Option<&str>,
    cids: &[String],
) -> Result<EmbeddingModelStatus, String> {
    let base = server_url.trim_end_matches('/');
    let client = http_client()?;

    // 只有显式传入的课程（开课中/复习模式）才允许从服务端拉取题库；
    // 没有课程时绝不能退化成“拉全站”，否则会把其他用户/课程的题库灌进本地。
    if cids.is_empty() {
        return Ok(get_vector_status(qa_db).await);
    }

    // 1. 如果提供了课程列表，优先按课程抓取题组
    let mut tids_to_fetch = std::collections::HashSet::new();
    for cid in cids {
        let url = format!("{base}/api/courses/{cid}");
        let mut req = client.get(&url);
        if let Some(key) = api_key {
            req = req.header("x-api-key", key);
        }
        if let Ok(resp) = req.send().await {
            if let Ok(data) = resp.json::<serde_json::Value>().await {
                if let Some(groups) = data["taskGroups"].as_array() {
                    for g in groups {
                        if let Some(tid) = g["tid"].as_str() {
                            tids_to_fetch.insert((cid.clone(), tid.to_string()));
                        }
                    }
                }
            }
        }
    }

    // 2. 从 /api/automation/tasks 发现这些课程缺失数据对应的题组。
    // 必须逐个 cid 过滤，服务端即使忽略 cid 参数也不能收录到其他课程。
    for cid in cids {
        let auto_url = format!("{base}/api/automation/tasks?type=all&limit=100&cid={cid}");
        let mut auto_req = client.get(&auto_url);
        if let Some(key) = api_key {
            auto_req = auto_req.header("x-api-key", key);
        }
        if let Ok(resp) = auto_req.send().await {
            if let Ok(data) = resp.json::<serde_json::Value>().await {
                if let Some(tasks) = data["tasks"].as_array() {
                    for t in tasks {
                        if t["cid"].as_str().is_some_and(|task_cid| task_cid != cid) {
                            continue;
                        }
                        if let Some(tid) = t["tid"].as_str() {
                            tids_to_fetch.insert((cid.clone(), tid.to_string()));
                        }
                    }
                }
            }
        }
    }

    // 3. 逐个题组拉取题目并落库 SQLite
    for (cid, tid) in tids_to_fetch {
        if let Ok(qs) = query_task_answers(server_url, api_key, &tid, if cid.is_empty() { None } else { Some(&cid) }).await {
            for q in qs {
                let Some(ref qid) = q.question_id else { continue };
                let stem_text = q.stem.clone().unwrap_or_default();
                let clean_opts: Option<Vec<QaUploadOption>> = q.options.as_ref().map(|opts| {
                    opts.iter()
                        .map(|o| QaUploadOption { id: o.id.clone(), text: o.text.clone() })
                        .collect()
                });
                let embedding = match q.stem_embedding {
                    Some(ref v) if v.len() == EMBEDDING_DIMENSIONS => v.clone(),
                    _ => {
                        let text = build_embedding_text(Some(&stem_text), clean_opts.as_deref());
                        compute_local_embedding(&text)
                    }
                };

                let answers: Vec<String> = q
                    .answers
                    .iter()
                    .filter(|a| a.is_correct)
                    .flat_map(|a| a.values.clone())
                    .collect();
                let images: Vec<BankImage> = q
                    .images
                    .iter()
                    .map(|image| BankImage {
                        pic_id: image.pic_id.clone(),
                        url: image.url.clone(),
                    })
                    .collect();

                let _ = qa_db.upsert_server_question(
                    if cid.is_empty() { None } else { Some(&cid) },
                    &tid,
                    qid,
                    q.question_type.as_deref().unwrap_or("single"),
                    &stem_text,
                    clean_opts.as_deref(),
                    &images,
                    &answers,
                    &embedding,
                ).await;
            }
        }
    }

    Ok(get_vector_status(qa_db).await)
}

/// 本地完成 512 维向量计算后搜索题目（结合 SQLite 本地题库向量特征与远程服务端搜索）
pub async fn search_questions_with_local_embedding(
    qa_db: &super::db::QaDatabase,
    server_url: &str,
    api_key: Option<&str>,
    query: &str,
    limit: usize,
) -> Result<Vec<QaSearchResultItem>, String> {
    search_questions_internal(qa_db, Some((server_url, api_key)), query, limit, true).await
}

/// 仅用本地题库检索：复用本地向量检索与关键词补充两步，跳过远端 `/api/questions/search`。
pub async fn search_questions_local_only(
    qa_db: &super::db::QaDatabase,
    query: &str,
    limit: usize,
) -> Result<Vec<QaSearchResultItem>, String> {
    search_questions_internal(qa_db, None, query, limit, false).await
}

async fn search_questions_internal(
    qa_db: &super::db::QaDatabase,
    remote: Option<(&str, Option<&str>)>,
    query: &str,
    limit: usize,
    include_remote: bool,
) -> Result<Vec<QaSearchResultItem>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(vec![]);
    }

    // 1. 本地计算 512 维特征向量
    let local_vector = compute_local_embedding(trimmed);

    let mut results: Vec<QaSearchResultItem> = Vec::new();
    let mut seen_qids = std::collections::HashSet::new();

    // 2. 从本地 SQLite 数据库中检索向量库
    let embedded = qa_db.load_all_embedded_questions().await.unwrap_or_default();
    for (item, emb) in embedded {
        let sim = cosine_similarity(&local_vector, &emb);
        let stem_text = item.stem.clone().unwrap_or_default();
        if sim > 0.3 || normalize_stem(&stem_text).contains(&normalize_stem(trimmed)) {
            seen_qids.insert(item.question_id.clone());
            results.push(QaSearchResultItem {
                question_id: item.question_id.clone(),
                tid: Some(item.tid.clone()),
                cid: if item.cid.is_empty() { None } else { Some(item.cid.clone()) },
                stem: stem_text,
                question_type: item.question_type.clone(),
                similarity: sim,
                answers: if !item.correct_answers.is_empty() {
                    item.correct_answers
                } else {
                    item.answers
                        .iter()
                        .filter(|a| a.is_correct)
                        .flat_map(|a| {
                            a.values.iter().map(|v| match v {
                                serde_json::Value::String(s) => s.clone(),
                                serde_json::Value::Bool(true) => "A".to_string(),
                                serde_json::Value::Bool(false) => "B".to_string(),
                                other => other.to_string(),
                            })
                        })
                        .collect()
                },
                source: "题库向量检索".into(),
                options: item.options.clone(),
                images: item
                    .images
                    .iter()
                    .map(|image| QaImage {
                        pic_id: image.pic_id.clone(),
                        url: image.url.clone(),
                    })
                    .collect(),
            });
        }
    }

    // 3. 检索本地 SQLite 题库中其他未生成向量的题目进行关键词补充
    let bank = qa_db.load_all_bank_questions().await.unwrap_or_default();
    for q in bank.into_values() {
        if seen_qids.contains(&q.question_id) {
            continue;
        }
        let clean_stem = q.stem.as_deref().map(strip_html_tags).unwrap_or_default();
        let clean_opts: Option<Vec<QaUploadOption>> = q.options.as_ref().map(|opts| {
            opts.iter()
                .map(|o| QaUploadOption {
                    id: o.id.clone(),
                    text: strip_html_tags(&o.text),
                })
                .collect()
        });
        let text = build_embedding_text(Some(&clean_stem), clean_opts.as_deref());
        let q_vec = compute_local_embedding(&text);
        let sim = cosine_similarity(&local_vector, &q_vec);
        if sim > 0.3 || normalize_stem(&clean_stem).contains(&normalize_stem(trimmed)) {
            seen_qids.insert(q.question_id.clone());
            let answers = if !q.correct_answers.is_empty() {
                q.correct_answers.clone()
            } else {
                q.answers
                    .iter()
                    .filter(|a| a.is_correct)
                    .flat_map(|a| {
                        a.values.iter().map(|v| match v {
                            serde_json::Value::String(s) => s.clone(),
                            serde_json::Value::Bool(true) => "A".to_string(),
                            serde_json::Value::Bool(false) => "B".to_string(),
                            other => other.to_string(),
                        })
                    })
                    .collect()
            };
            results.push(QaSearchResultItem {
                question_id: q.question_id,
                tid: Some(q.tid),
                cid: if q.cid.is_empty() { None } else { Some(q.cid) },
                stem: clean_stem,
                question_type: q.question_type,
                similarity: sim,
                answers,
                source: "题库语义检索".into(),
                options: clean_opts,
                images: q
                    .images
                    .iter()
                    .map(|image| QaImage {
                        pic_id: image.pic_id.clone(),
                        url: image.url.clone(),
                    })
                    .collect(),
            });
        }
    }

    // 4. 若网络可用，向远程服务端发起检索补充跨课程数据
    if include_remote {
        if let Some((server_url, api_key)) = remote {
            if let Ok(client) = http_client() {
                let base = server_url.trim_end_matches('/');
                let url = format!("{base}/api/questions/search");
                let search_payload = serde_json::json!({
                    "q": trimmed,
                    "embedding": local_vector,
                    "limit": limit.min(20),
                });

                let mut req = client.post(&url).json(&search_payload);
                if let Some(key) = api_key {
                    let trimmed_key = key.trim();
                    if !trimmed_key.is_empty() {
                        req = req.header("x-api-key", trimmed_key);
                    }
                }

                if let Ok(resp) = req.send().await {
                    if resp.status().is_success() {
                        if let Ok(data) = resp.json::<serde_json::Value>().await {
                            if let Some(list) = data["results"].as_array() {
                                for row in list {
                                    let qid = row["questionId"]
                                        .as_str()
                                        .or_else(|| row["question_id"].as_str())
                                        .or_else(|| row["id"].as_i64().map(|id| id.to_string().leak() as &str))
                                        .unwrap_or("")
                                        .to_string();

                                    if !qid.is_empty() && !seen_qids.contains(&qid) {
                                        seen_qids.insert(qid.clone());
                                        let sim = row["similarity"].as_f64().unwrap_or(0.85);
                                        let stem = row["stem"].as_str().unwrap_or("").to_string();
                                        let q_type = row["type"].as_str().unwrap_or("single").to_string();
                                        let opts = row["options"].as_array().map(|arr| {
                                            arr.iter()
                                                .filter_map(|o| {
                                                    Some(QaUploadOption {
                                                        id: o["id"].as_str()?.to_string(),
                                                        text: o["text"].as_str()?.to_string(),
                                                    })
                                                })
                                                .collect()
                                        });
                                        let answers = row["answers"]
                                            .as_array()
                                            .map(|arr| {
                                                arr.iter()
                                                    .filter_map(|v| v.as_str().map(str::to_string))
                                                    .collect()
                                            })
                                            .unwrap_or_default();
                                        let images = row["images"]
                                            .as_array()
                                            .map(|arr| {
                                                arr.iter()
                                                    .filter_map(|image| {
                                                        Some(QaImage {
                                                            pic_id: image["pic_id"].as_str()?.to_string(),
                                                            url: image["url"].as_str().unwrap_or("").to_string(),
                                                        })
                                                    })
                                                    .collect()
                                            })
                                            .unwrap_or_default();
                                        results.push(QaSearchResultItem {
                                            question_id: qid,
                                            tid: row["tid"].as_str().map(str::to_string),
                                            cid: row["cid"].as_str().map(str::to_string),
                                            stem,
                                            question_type: q_type,
                                            similarity: sim,
                                            answers,
                                            source: "服务端共享题库".into(),
                                            options: opts,
                                            images,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 按相似度倒序排序
    results.sort_by(|a, b| b.similarity.partial_cmp(&a.similarity).unwrap_or(std::cmp::Ordering::Equal));
    results.truncate(limit);
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1x1 RGBA PNG, used as a valid image payload in image-resolution tests.
    pub(crate) const TEST_PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg==";

    #[tokio::test]
    async fn fetch_qa_image_as_data_uri_follows_redirect_to_public_url() {
        use crate::uooc::tests::Server;

        // First server returns a 302 to a second loopback server that serves raw PNG bytes.
        let image_server = Server::bytes(move |_request| {
            let bytes = base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                TEST_PNG_BASE64,
            )
            .unwrap();
            (200, bytes, "Content-Type: image/png\r\n".into())
        });
        let redirect_server = {
            let location = format!("{}/public/image.png", image_server.base);
            Server::bytes(move |_request| {
                (
                    302,
                    Vec::new(),
                    format!("Location: {location}\r\n").into(),
                )
            })
        };

        let result = fetch_qa_image_as_data_uri(
            &redirect_server.base,
            Some("test-key"),
            "pic-302",
        )
        .await
        .unwrap();
        assert_eq!(
            result.as_deref(),
            Some(format!("data:image/png;base64,{TEST_PNG_BASE64}").as_str())
        );
    }

    #[tokio::test]
    async fn fetch_qa_image_as_data_uri_accepts_direct_bytes_and_rejects_bad_payloads() {
        use crate::uooc::tests::Server;

        let direct = Server::bytes(move |request| {
            assert_eq!(request.path, "/api/images/pic-direct");
            assert_eq!(request.headers.get("x-api-key").map(String::as_str), Some("test-key"));
            let bytes = base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                TEST_PNG_BASE64,
            )
            .unwrap();
            (200, bytes, "Content-Type: application/octet-stream\r\n".into())
        });
        let result = fetch_qa_image_as_data_uri(&direct.base, Some("test-key"), "pic-direct")
            .await
            .unwrap();
        assert_eq!(
            result.as_deref(),
            Some(format!("data:image/png;base64,{TEST_PNG_BASE64}").as_str())
        );

        let not_found = Server::bytes(move |_request| (404, b"missing".to_vec(), String::new()));
        assert_eq!(
            fetch_qa_image_as_data_uri(&not_found.base, None, "missing")
                .await
                .unwrap(),
            None
        );

        let not_image = Server::bytes(move |_request| {
            (200, b"this is not an image".to_vec(), "Content-Type: text/plain\r\n".into())
        });
        assert_eq!(
            fetch_qa_image_as_data_uri(&not_image.base, None, "text")
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn fetch_qa_image_as_data_uri_rejects_oversized_body_without_buffering_all() {
        use crate::uooc::tests::Server;

        // 1 MiB + 1 bytes of valid PNG prefix followed by padding — the current
        // implementation calls response.bytes() (buffering the whole body) before
        // checking the limit, so it must be changed to streaming chunk reads.
        let oversized = Server::bytes(move |_request| {
            let mut bytes = base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                TEST_PNG_BASE64,
            )
            .unwrap();
            bytes.resize(1024 * 1024 + 1, 0);
            (200, bytes, "Content-Type: image/png\r\n".into())
        });
        let result = fetch_qa_image_as_data_uri(&oversized.base, None, "oversized")
            .await
            .unwrap();
        assert_eq!(result, None, "oversized image must be rejected");
    }

    #[tokio::test]
    async fn fetch_qa_image_as_data_uri_rejects_malicious_pic_id_before_any_request() {
        use crate::uooc::tests::Server;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let hits = Arc::new(AtomicUsize::new(0));
        let observed = hits.clone();
        let server = Server::bytes(move |_request| {
            observed.fetch_add(1, Ordering::SeqCst);
            (
                200,
                base64::Engine::decode(
                    &base64::engine::general_purpose::STANDARD,
                    TEST_PNG_BASE64,
                )
                .unwrap(),
                "Content-Type: image/png\r\n".into(),
            )
        });
        for malicious in [
            "../auth/device/code",
            "..\\auth\\device\\code",
            "a/b",
            "a?token=1",
            "a#frag",
            "pic\u{0000}id",
            "",
            "..",
        ] {
            let result = fetch_qa_image_as_data_uri(&server.base, None, malicious)
                .await
                .unwrap();
            assert_eq!(result, None, "malicious pic_id must be rejected: {malicious:?}");
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "no request must be sent for invalid pic_id"
        );
    }

    #[test]
    fn strip_html_tags_removes_tags_and_preserves_clean_text() {
        assert_eq!(strip_html_tags("<p>题干内容</p>"), "题干内容");
        assert_eq!(strip_html_tags("选项A<br/>"), "选项A");
        assert_eq!(strip_html_tags("<span style='color:red;'>高亮</span>"), "高亮");
        assert_eq!(strip_html_tags("<!-- 注释 -->题干"), "题干");
        assert_eq!(
            strip_html_tags("<p><span style=\"color: red;\"><strong>微积分基本定理</strong></span></p>"),
            "微积分基本定理"
        );
        assert_eq!(
            strip_html_tags("<div><span><span style='background: yellow;'>嵌套<em>高亮</em>文本</span></span></div>"),
            "嵌套 高亮 文本"
        );
        assert_eq!(
            strip_html_tags("若 x < y 且 z > 0，则下列结论正确的是？"),
            "若 x < y 且 z > 0，则下列结论正确的是？"
        );
    }

    #[test]
    fn build_qa_upload_question_normalizes_to_option_ids_and_strips_html() {
        // 1. Single choice: HTML stripped from stem and options, answers normalized to option IDs
        let q_choice = Question {
            id: "101".into(),
            text: "<p>以下关于矩阵初等变换的说法中正确的是？</p>".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "<p>初等变换改变矩阵的秩</p>".into() },
                OptionItem { id: "B".into(), text: "<span>初等变换不改变矩阵的秩</span>".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        };
        // Answer given as option text content
        let answers_text = vec!["初等变换不改变矩阵的秩".to_string()];
        let upload_q = build_qa_upload_question(&q_choice, Some(&answers_text), None, false, &mut UploadContext::new());

        assert_eq!(upload_q.stem.as_deref(), Some("以下关于矩阵初等变换的说法中正确的是？"));
        let opts = upload_q.options.unwrap();
        assert_eq!(opts[0].text, "初等变换改变矩阵的秩");
        assert_eq!(opts[1].text, "初等变换不改变矩阵的秩");
        // MUST BE option ID ["B"], NOT text!
        assert_eq!(upload_q.correct_answers, Some(vec![serde_json::Value::String("B".into())]));

        // 2. Judge question: answer normalized to boolean [true] or [false]
        let q_judge = Question {
            id: "102".into(),
            text: "<p>所有初等函数在其定义域内均连续。</p>".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "正确".into() },
                OptionItem { id: "B".into(), text: "错误".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        };
        let answers_judge = vec!["正确".to_string()];
        let upload_judge = build_qa_upload_question(&q_judge, Some(&answers_judge), None, false, &mut UploadContext::new());
        assert_eq!(upload_judge.question_type, "judge");
        assert_eq!(upload_judge.correct_answers, Some(vec![serde_json::Value::Bool(true)]));

        // 3. Text question: no options, blanks set
        let q_text = Question {
            id: "103".into(),
            text: "<p>微积分基本公式又称作____公式。</p>".into(),
            kind: Kind::Text,
            options: vec![],
            blanks: 1,
            images: vec![],
            question_type_code: None,
        };
        let answers_fill = vec!["牛顿-莱布尼茨".to_string()];
        let upload_text = build_qa_upload_question(&q_text, Some(&answers_fill), None, false, &mut UploadContext::new());
        assert_eq!(upload_text.question_type, "text");
        assert!(upload_text.options.is_none());
        assert_eq!(upload_text.blanks, Some(1));
        assert_eq!(upload_text.correct_answers, Some(vec![serde_json::Value::String("牛顿-莱布尼茨".into())]));
    }

    #[test]
    fn stem_normalization_and_hashing_matches_specification() {
        let raw = "<p> 关于微积分基本定理，下列说法正确的是？ &nbsp; </p>";
        let normalized = normalize_stem(raw);
        assert_eq!(normalized, "关于微积分基本定理，下列说法正确的是？");
        let hash = hash_stem(raw);
        assert_eq!(hash.len(), 64);
        assert_eq!(hash, hash_stem("关于微积分基本定理，下列说法正确的是？"));

        // 验证嵌套标签与带样式的标签规范化
        let nested = "<p><span style=\"color: red;\"><strong>微积分基本定理</strong></span></p>";
        assert_eq!(normalize_stem(nested), "微积分基本定理");

        // 必须与上游 normalizeStem 完全一致：其 stripHtml 使用宽松的 `<[^>]*>`，
        // 因此 `x < y 且 z >` 之间的内容也会被当作标签片段移除。
        let math_stem = "若 x < y 且 z > 0，则下列结论正确的是？";
        assert_eq!(normalize_stem(math_stem), "若 x 0，则下列结论正确的是？");
    }

    #[test]
    fn local_embedding_vector_has_correct_dimension_and_unit_norm() {
        let text1 = "高等数学微积分定理分析";
        let text2 = "高等数学微积分定理证明";
        let text3 = "近代史纲要重大历史事件总结";

        let vec1 = compute_local_embedding(text1);
        let vec2 = compute_local_embedding(text2);
        let vec3 = compute_local_embedding(text3);

        assert_eq!(vec1.len(), EMBEDDING_DIMENSIONS);
        assert_eq!(vec2.len(), EMBEDDING_DIMENSIONS);
        assert_eq!(vec3.len(), EMBEDDING_DIMENSIONS);

        let norm1: f32 = vec1.iter().map(|v| v * v).sum();
        assert!((norm1.sqrt() - 1.0).abs() < 1e-4);

        let sim12 = cosine_similarity(&vec1, &vec2);
        let sim13 = cosine_similarity(&vec1, &vec3);

        // 相似主题的文本余弦相似度应当高于不同主题文本
        assert!(sim12 > sim13);
    }

    #[test]
    fn match_answers_extracts_correct_and_wrong_answers() {
        let qa_questions = vec![
            QaQuestion {
                id: Some(1),
                tid: Some("t1".into()),
                question_id: Some("q1".into()),
                question_type: Some("single".into()),
                stem: Some("1 + 1 = ?".into()),
                stem_hash: Some(hash_stem("1 + 1 = ?")),
                options: Some(vec![
                    QaOption { id: "opt-a".into(), text: "2".into() },
                    QaOption { id: "opt-b".into(), text: "3".into() },
                ]),
                answers: vec![
                    QaAnswer {
                        id: Some(10),
                        values: vec!["opt-a".into()],
                        is_correct: true,
                        confidence: Some(1.0),
                    },
                ],
                images: Vec::new(),
                stem_embedding: None,
            },
            QaQuestion {
                id: Some(2),
                tid: Some("t1".into()),
                question_id: Some("q2".into()),
                question_type: Some("single".into()),
                stem: Some("<p>地球是平的吗？</p>".into()),
                stem_hash: Some(hash_stem("地球是平的吗？")),
                options: None,
                answers: vec![
                    QaAnswer {
                        id: Some(11),
                        values: vec!["A".into()],
                        is_correct: false,
                        confidence: Some(0.5),
                    },
                ],
                images: Vec::new(),
                stem_embedding: None,
            },
        ];

        let local_questions = vec![
            Question {
                id: "q1".into(),
                text: "1 + 1 = ?".into(),
                kind: Kind::Single,
                options: vec![
                    OptionItem { id: "opt-a".into(), text: "2".into() },
                    OptionItem { id: "opt-b".into(), text: "3".into() },
                ],
                blanks: 0,
                images: vec![],
                question_type_code: None,
            },
            Question {
                id: "q2".into(),
                text: "地球是平的吗？".into(),
                kind: Kind::Single,
                options: vec![
                    OptionItem { id: "A".into(), text: "是".into() },
                    OptionItem { id: "B".into(), text: "否".into() },
                ],
                blanks: 0,
                images: vec![],
                question_type_code: None,
            },
        ];

        let result = match_answers(&qa_questions, &local_questions);
        assert_eq!(result.matched_answers.get("q1"), Some(&vec!["opt-a".into()]));
        // q2 为单选/判断且 A 被排除，通过逻辑排除法自动推导 B 为唯一正确答案
        assert_eq!(result.matched_answers.get("q2"), Some(&vec!["B".into()]));
        assert_eq!(result.wrong_options.get("q2"), Some(&vec!["A".into()]));
        assert!(result.reviews.iter().any(|r| r.question_id == "q1" && r.message.contains("命中标准答案")));
        assert!(result.reviews.iter().any(|r| r.question_id == "q2" && r.message.contains("自动推导")));
    }

    #[tokio::test]
    async fn local_bank_and_sync_missing_to_server() {
        use crate::uooc::tests::Server;
        use serde_json::json;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let db_path = dir.path().join("quiz_qa_bank.db");
        let qa_db = super::super::db::QaDatabase::open(&db_path).await.unwrap();

        let mut answers = Answers::new();
        answers.insert("q1".into(), vec!["A".into()]);
        let questions = vec![Question {
            id: "q1".into(),
            text: "1 + 1 = ?".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "2".into() },
                OptionItem { id: "B".into(), text: "3".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        }];

        // 1. Record passed quiz into local bank
        let recorded = record_passed_quiz(&qa_db, "200", "100", &questions, &answers, None).await.unwrap();
        assert_eq!(recorded, 1);
        let bank = qa_db.load_all_bank_questions().await.unwrap();
        assert_eq!(bank.len(), 1);
        assert_eq!(bank.get("100:q1").unwrap().uploaded, false);

        // 2. Mock server for match and batch upload
        let match_calls = Arc::new(AtomicUsize::new(0));
        let match_calls_clone = match_calls.clone();
        let upload_calls = Arc::new(AtomicUsize::new(0));
        let upload_calls_clone = upload_calls.clone();

        let server = Server::new(move |request| {
            if request.path == "/api/automation/match" && request.method == "POST" {
                match_calls_clone.fetch_add(1, Ordering::SeqCst);
                return json!({
                    "ok": true,
                    "missingOnServer": [
                        { "cid": "200", "tid": "100", "questionId": "q1" }
                    ]
                });
            }
            if request.path == "/api/upload/batch" && request.method == "POST" {
                upload_calls_clone.fetch_add(1, Ordering::SeqCst);
                let body: serde_json::Value = serde_json::from_str(&request.body).unwrap();
                assert_eq!(body["tid"], "100");
                assert_eq!(body["questions"][0]["question_id"], "q1");
                return json!({
                    "ok": true,
                    "results": [{ "question_id": "q1", "action": "added_correct" }]
                });
            }
            json!({ "error": "not found" })
        });

        let uploaded_count = sync_missing_to_server(&qa_db, &server.base, Some("test_key"), Some("200"), Some("100"), false, None)
            .await
            .unwrap();
        assert_eq!(uploaded_count, 1);
        assert_eq!(match_calls.load(Ordering::SeqCst), 1);
        assert_eq!(upload_calls.load(Ordering::SeqCst), 1);

        // Check local bank marked as uploaded
        let updated_bank = qa_db.load_all_bank_questions().await.unwrap();
        assert_eq!(updated_bank.get("100:q1").unwrap().uploaded, true);
    }

    #[tokio::test]
    async fn force_upload_resubmits_already_uploaded_questions() {
        use crate::uooc::tests::Server;
        use serde_json::json;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let qa_db = super::super::db::QaDatabase::open(&dir.path().join("qa.db"))
            .await
            .unwrap();

        let mut answers = Answers::new();
        answers.insert("q1".into(), vec!["A".into()]);
        let questions = vec![Question {
            id: "q1".into(),
            text: "1 + 1 = ?".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "2".into() },
                OptionItem { id: "B".into(), text: "3".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        }];
        record_passed_quiz(&qa_db, "200", "100", &questions, &answers, None)
            .await
            .unwrap();
        // 模拟历史上已成功上传过，但服务端后来丢失了正确答案。
        qa_db.mark_questions_uploaded(&["q1".to_string()])
            .await
            .unwrap();

        let upload_calls = Arc::new(AtomicUsize::new(0));
        let upload_calls_clone = upload_calls.clone();
        let server = Server::new(move |request| {
            if request.path == "/api/automation/match" && request.method == "POST" {
                // 服务端认为题目都在，但没有正确答案，只能靠强制重传补答案。
                return json!({"ok": true, "missingOnServer": []});
            }
            if request.path == "/api/upload/batch" && request.method == "POST" {
                upload_calls_clone.fetch_add(1, Ordering::SeqCst);
                return json!({"ok": true, "results": []});
            }
            json!({"error": "not found"})
        });

        let normal = sync_missing_to_server(
            &qa_db,
            &server.base,
            Some("test_key"),
            Some("200"),
            Some("100"),
            false,
            None,
        )
        .await
        .unwrap();
        assert_eq!(normal, 0);
        assert_eq!(upload_calls.load(Ordering::SeqCst), 0);

        let repaired = sync_missing_to_server(
            &qa_db,
            &server.base,
            Some("test_key"),
            Some("200"),
            Some("100"),
            true,
            None,
        )
        .await
        .unwrap();
        assert_eq!(repaired, 1);
        assert_eq!(upload_calls.load(Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(dir.path());
    }

    #[tokio::test]
    async fn device_auth_and_api_key_retrieval_flow() {
        use crate::uooc::tests::Server;
        use serde_json::json;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let poll_count = Arc::new(AtomicUsize::new(0));
        let poll_count_clone = poll_count.clone();

        let server = Server::new(move |request| {
            if request.path == "/api/auth/device/code" && request.method == "POST" {
                return json!({
                    "device_code": "dev-code-12345",
                    "user_code": "ABCD-1234",
                    "verification_uri": format!("{}/device", crate::uooc::model::DEFAULT_QA_SERVER_URL),
                    "verification_uri_complete": format!("{}/device?user_code=ABCD-1234", crate::uooc::model::DEFAULT_QA_SERVER_URL),
                    "expires_in": 1800,
                    "interval": 5
                });
            }
            if request.path == "/api/auth/device/token" && request.method == "POST" {
                let call = poll_count_clone.fetch_add(1, Ordering::SeqCst);
                if call == 0 {
                    // First poll is pending (simulate 400 Bad Request with error: authorization_pending)
                    // Server::new returns 200 by default, so we can check bytes below or return error field
                    return json!({ "error": "authorization_pending" });
                }
                return json!({
                    "access_token": "mock-access-token-xyz",
                    "token_type": "Bearer",
                    "expires_in": 2678400
                });
            }
            if request.path == "/api/auth/api-key/create" && request.method == "POST" {
                assert!(request.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("authorization") && v.contains("mock-access-token-xyz")));
                return json!({
                    "key": "uooc_device_auth_key_8888",
                    "id": "key_id_1"
                });
            }
            json!({ "error": "unmatched route" })
        });

        // 1. Request device code
        let code_res = request_device_code(&server.base).await.unwrap();
        assert_eq!(code_res.device_code, "dev-code-12345");
        assert_eq!(code_res.user_code, "ABCD-1234");
        assert_eq!(
            code_res.verification_uri_complete,
            format!("{}/device?user_code=ABCD-1234", crate::uooc::model::DEFAULT_QA_SERVER_URL)
        );

        // 2. Poll token endpoint: first call returns pending
        let poll1 = poll_device_token(&server.base, &code_res.device_code).await.unwrap();
        assert_eq!(poll1.status, "pending");

        // 3. Second call returns success with created API Key
        let token_res = poll_device_token(&server.base, &code_res.device_code).await.unwrap();
        assert_eq!(token_res.status, "success");
        assert_eq!(token_res.api_key.as_deref(), Some("uooc_device_auth_key_8888"));
    }

    #[tokio::test]
    async fn manual_upload_all_local_bank() {
        use crate::uooc::tests::Server;
        use serde_json::json;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let db_path = dir.path().join("quiz_qa_bank.db");
        let qa_db = super::super::db::QaDatabase::open(&db_path).await.unwrap();

        let mut answers1 = Answers::new();
        answers1.insert("q1".into(), vec!["A".into()]);
        let questions1 = vec![Question {
            id: "q1".into(),
            text: "测试单选1".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "选项A".into() },
                OptionItem { id: "B".into(), text: "选项B".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        }];
        record_passed_quiz(&qa_db, "10", "101", &questions1, &answers1, None).await.unwrap();

        let mut answers2 = Answers::new();
        answers2.insert("q2".into(), vec!["B".into(), "C".into()]);
        let questions2 = vec![Question {
            id: "q2".into(),
            text: "测试多选2".into(),
            kind: Kind::Multiple,
            options: vec![
                OptionItem { id: "A".into(), text: "A".into() },
                OptionItem { id: "B".into(), text: "B".into() },
                OptionItem { id: "C".into(), text: "C".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        }];
        record_passed_quiz(&qa_db, "10", "102", &questions2, &answers2, None).await.unwrap();

        let upload_calls = Arc::new(AtomicUsize::new(0));
        let upload_calls_clone = upload_calls.clone();

        let server = Server::new(move |request| {
            if request.path == "/api/upload/batch" && request.method == "POST" {
                upload_calls_clone.fetch_add(1, Ordering::SeqCst);
                return json!({ "ok": true, "results": [] });
            }
            json!({ "error": "not found" })
        });

        let uploaded_count = upload_all_local_bank(&qa_db, &server.base, Some("mock-key"), None).await.unwrap();
        assert_eq!(uploaded_count, 2);
        assert_eq!(upload_calls.load(Ordering::SeqCst), 2); // 2 different tids (101 and 102)

        let bank = qa_db.load_all_bank_questions().await.unwrap();
        assert!(bank.get("101:q1").unwrap().uploaded);
        assert!(bank.get("102:q2").unwrap().uploaded);
    }

    #[test]
    fn parse_exam_view_exposes_per_question_correctness() {
        // 真实 /exam/view 形态：每题自带 score（满分）与 grade_score（得分）。
        let json_data = serde_json::json!({
            "code": 1,
            "data": {
                "task": {"name": "艺术的星空", "score": "3.00"},
                "questions": [
                    {
                        "id": 111, "type": "10", "question": "正确题",
                        "options_app": [{"key":"A","value":"a"},{"key":"B","value":"b"}],
                        "answer": ["A"], "student_answer": ["A"],
                        "score": "1.50", "grade_score": "1.50"
                    },
                    {
                        "id": 222, "type": "10", "question": "错误题",
                        "options_app": [{"key":"A","value":"a"},{"key":"B","value":"b"}],
                        "answer": ["B"], "student_answer": ["C"],
                        "score": "1.50", "grade_score": 0
                    },
                    {
                        "id": 333, "type": "10", "question": "部分得分题",
                        "options_app": [{"key":"A","value":"a"},{"key":"B","value":"b"}],
                        "answer": ["A","B"], "student_answer": ["A"],
                        "score": "2.00", "grade_score": "1.00"
                    }
                ]
            }
        });
        let raw = serde_json::to_vec(&json_data).unwrap();
        let details = parse_exam_view_details(&raw).unwrap();

        assert_eq!(details.question_results.len(), 3);
        let q1 = &details.question_results["111"];
        assert!(q1.correct);
        assert_eq!(q1.earned, Some(1.5));
        assert_eq!(q1.total, Some(1.5));

        let q2 = &details.question_results["222"];
        assert!(!q2.correct, "0 分必须判错");
        assert_eq!(q2.earned, Some(0.0));

        let q3 = &details.question_results["333"];
        assert!(!q3.correct, "部分得分不算正确");
        assert_eq!(q3.earned, Some(1.0));
        assert_eq!(q3.total, Some(2.0));
    }

    #[test]
    fn parse_exam_view_json_and_html_variants() {
        // Test JSON format (with anti-confusion option text extraction)
        let json_data = serde_json::json!({
            "code": 1,
            "data": {
                "questions": [
                    {
                        "id": 2057971114,
                        "stem": "关于微积分基本定理",
                        "type": "single",
                        "options_app": [
                            { "key": "A", "value": "连续函数一定可积" },
                            { "key": "B", "value": "可积函数一定连续" }
                        ],
                        "answer": "A"
                    }
                ]
            }
        });
        let raw_json = serde_json::to_vec(&json_data).unwrap();
        let (qs, ans) = parse_exam_view(&raw_json).unwrap();
        assert_eq!(qs.len(), 1);
        assert_eq!(qs[0].id, "2057971114");
        // Anti-confusion ensures answer is stored as the option text content
        assert_eq!(ans.get("2057971114"), Some(&vec!["连续函数一定可积".into()]));

        // Test HTML format with .queContainer
        let html = r#"
            <div class="exam-review">
                <div class="queContainer" id="que_101">
                    <div class="ti-q">深圳大学建校于哪一年？</div>
                    <label class="ti-a"><input type="radio" value="1980">1980年</label>
                    <label class="ti-a"><input type="radio" value="1983">1983年</label>
                    <div class="rightAnswer">正确答案：B (1983年)</div>
                </div>
            </div>
        "#;
        let (qs_html, ans_html) = parse_exam_view(html.as_bytes()).unwrap();
        assert_eq!(qs_html.len(), 1);
        assert_eq!(qs_html[0].id, "que_101");
        assert_eq!(ans_html.get("que_101"), Some(&vec!["B".into()]));
    }

    #[test]
    fn anti_confusion_text_matching_against_shuffled_options() {
        // 模拟题库中收录的答案：存放的是文本内容 "ALphaGo围棋比赛大获全胜"（或旧选项在 C）
        let qa_questions = vec![QaQuestion {
            id: Some(1),
            tid: Some("t1".into()),
            question_id: Some("2057971114".into()),
            question_type: Some("single".into()),
            stem: Some("人工智能发展的第三次高潮期的典型代表是（   ）。".into()),
            stem_hash: Some(hash_stem("人工智能发展的第三次高潮期的典型代表是（   ）。")),
            options: Some(vec![
                QaOption { id: "A".into(), text: "美国达特茅斯学院“侃谈会”的举办".into() },
                QaOption { id: "B".into(), text: "国际互联网技术的发展".into() },
                QaOption { id: "C".into(), text: "ALphaGo围棋比赛大获全胜".into() },
            ]),
            answers: vec![
                QaAnswer {
                    id: Some(101),
                    // 题库中存的是文本内容（防混淆标准载体）
                    values: vec!["ALphaGo围棋比赛大获全胜".into()],
                    is_correct: true,
                    confidence: Some(1.0),
                },
                QaAnswer {
                    id: Some(102),
                    // 题库中已排除错误选项
                    values: vec!["国际互联网技术的发展".into()],
                    is_correct: false,
                    confidence: Some(0.5),
                },
            ],
            images: Vec::new(),
            stem_embedding: None,
        }];

        // 当前试卷打开时，UOOC 选项顺序被随机打乱："ALphaGo" 被打乱到了 A，"国际互联网" 被打乱到了 C
        let local_shuffled_questions = vec![Question {
            id: "2057971114".into(),
            text: "人工智能发展的第三次高潮期的典型代表是（   ）。".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "current_A".into(), text: "ALphaGo围棋比赛大获全胜".into() },
                OptionItem { id: "current_B".into(), text: "美国达特茅斯学院“侃谈会”的举办".into() },
                OptionItem { id: "current_C".into(), text: "国际互联网技术的发展".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        }];

        let result = match_answers(&qa_questions, &local_shuffled_questions);
        // 核心验证：通过文本内容反查，正确选中国当前的真实 ID "current_A"，彻底对冲乱序
        assert_eq!(result.matched_answers.get("2057971114"), Some(&vec!["current_A".into()]));
        // 核心验证：错误选项排除也准确反查到了当前被打乱为 "current_C" 的选项
        assert_eq!(result.wrong_options.get("2057971114"), Some(&vec!["current_C".into()]));
    }

    #[test]
    fn parse_and_align_task_paper_with_real_id() {
        let tp_json = serde_json::json!({
            "code": 1,
            "data": {
                "questions": [
                    {
                        "id": 2057971114,
                        "type": "10",
                        "question": "1 + 1 = ?",
                        "options_app": [
                            { "key": "A", "value": "2" },
                            { "key": "B", "value": "3" }
                        ],
                        "answer": "A"
                    }
                ]
            }
        });
        let raw = serde_json::to_vec(&tp_json).unwrap();
        let (tp_questions, tp_answers) = parse_task_paper(&raw).unwrap();
        assert_eq!(tp_questions.len(), 1);
        assert_eq!(tp_questions[0].id, "2057971114");
        // 官网原始题型代码必须保留，供提交时精确区分 type 40/50 的 read 标记。
        assert_eq!(tp_questions[0].question_type_code.as_deref(), Some("10"));
        assert_eq!(tp_answers.get("2057971114"), Some(&vec!["2".into()]));

        // DOM 解析出的临时 ID（如 q0:answers[1]）
        let mut dom_questions = vec![Question {
            id: "q0:answers[1]".into(),
            text: "1. 1 + 1 = ?".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "选项 2".into() },
                OptionItem { id: "B".into(), text: "选项 3".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        }];

        align_paper_with_task_paper(&mut dom_questions, &tp_questions);
        // 题目 ID 对齐为服务端的真实单题 ID
        assert_eq!(dom_questions[0].id, "2057971114");
        // 题干纯净化为 getTaskPaper 里的标准题干
        assert_eq!(dom_questions[0].text, "1 + 1 = ?");
    }

    #[test]
    fn extract_answers_content_converts_ids_to_text() {
        let questions = vec![Question {
            id: "q10".into(),
            text: "测试题".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "opt_1".into(), text: "正确答案文本".into() },
                OptionItem { id: "opt_2".into(), text: "错误答案文本".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        }];

        let mut answers = Answers::new();
        answers.insert("q10".into(), vec!["opt_1".into()]);

        let content_answers = extract_answers_content(&answers, &questions);
        assert_eq!(content_answers.get("q10"), Some(&vec!["正确答案文本".into()]));
    }

    #[test]
    fn build_embedding_text_combines_stem_and_options() {
        let stem = "关于定积分中值定理的说法";
        let options = vec![
            QaUploadOption { id: "A".into(), text: "连续函数在闭区间上必可积".into() },
            QaUploadOption { id: "B".into(), text: "B. 可导函数必连续".into() },
        ];
        let text = build_embedding_text(Some(stem), Some(&options));
        assert!(text.contains("关于定积分中值定理的说法"));
        assert!(text.contains("A. 连续函数在闭区间上必可积"));
        assert!(text.contains("B. 可导函数必连续"));
    }

    #[tokio::test]
    async fn search_questions_works_offline_with_local_bank_and_cache() {
        use tempfile::tempdir;
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("quiz_qa_bank.db");
        let qa_db = super::super::db::QaDatabase::open(&db_path).await.unwrap();

        // 写入本地题库
        let mut answers = Answers::new();
        answers.insert("local_q1".into(), vec!["A".into()]);
        let questions = vec![Question {
            id: "local_q1".into(),
            text: "离线本地高等数学定积分中值定理题目".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "连续函数在闭区间上可积".into() },
                OptionItem { id: "B".into(), text: "不连续函数一定不可积".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        }];
        record_passed_quiz(&qa_db, "101", "201", &questions, &answers, None).await.unwrap();

        // 当给出一个完全不存在且连不上的服务器地址时（离线状况）
        let results = search_questions_with_local_embedding(
            &qa_db,
            "http://127.0.0.1:54321", // 不可达的离线地址
            None,
            "高等数学定积分",
            10,
        )
        .await
        .unwrap();

        // 离线状况下依然可以完成向量与题库检索
        assert!(!results.is_empty());
        assert!(results.iter().any(|r| r.question_id == "local_q1"));
    }

    #[tokio::test]
    async fn completed_exam_view_with_user_response_parsing_and_grading() {
        use tempfile::tempdir;

        // 1. Verify sanitize_task_id handles URL anchors
        assert_eq!(sanitize_task_id("1243266098%23%23anchor1086731163"), "1243266098");
        assert_eq!(sanitize_task_id("1243266098##anchor1086731163"), "1243266098");
        assert_eq!(sanitize_task_id("1243266098"), "1243266098");

        // 2. Parse real API response where finished:true, answer: [], student_answer provided, grade_score vs score
        let json_data = serde_json::json!({
            "code": 1,
            "msg": "",
            "data": {
                "questions": [
                    {
                        "id": 1936609374,
                        "course_id": "16669",
                        "type": "10",
                        "question": "有关《送琴师毛敏仲北行》的朝代和作者说法正确的是？",
                        "level": "10",
                        "options": {
                            "A": "唐代杜甫",
                            "B": "<p>北宋汪元量</p>",
                            "C": "南宋汪元量",
                            "D": "汉代杨雄"
                        },
                        "answer": [],
                        "tips": "",
                        "parent": 1163945558,
                        "is_subjective": 0,
                        "level_text": "易",
                        "type_text": "单选题",
                        "score": "10.00",
                        "grade_score": "10.00",
                        "student_answer": ["C"],
                        "options_app": [
                            { "key": "A", "value": "唐代杜甫" },
                            { "key": "B", "value": "<p>北宋汪元量</p>" },
                            { "key": "C", "value": "南宋汪元量" },
                            { "key": "D", "value": "汉代杨雄" }
                        ]
                    },
                    {
                        "id": 1364977843,
                        "course_id": "16669",
                        "type": "10",
                        "question": "诗句“徒把金戈挽落晖，南冠无奈北风吹。”里的南冠和北风分别指的是什么？",
                        "options": {
                            "A": "南冠是汉人，北风是蒙古人",
                            "B": "南冠是蒙古人，北风是汉人"
                        },
                        "answer": [],
                        "score": "10.00",
                        "grade_score": "10.00",
                        "student_answer": ["A"],
                        "options_app": [
                            { "key": "A", "value": "南冠是汉人，北风是蒙古人" },
                            { "key": "B", "value": "南冠是蒙古人，北风是汉人" }
                        ]
                    },
                    {
                        "id": 368453321,
                        "course_id": "16669",
                        "type": "10",
                        "question": "李清照为他写了一首脍炙人口的诗：“生当作人杰,死亦为鬼雄。”，这个“他”是指谁？",
                        "options": { "A": "诸葛亮", "D": "项羽" },
                        "answer": [],
                        "score": "10.00",
                        "grade_score": "10.00",
                        "student_answer": ["D"],
                        "options_app": [
                            { "key": "A", "value": "诸葛亮" },
                            { "key": "D", "value": "项羽" }
                        ]
                    },
                    {
                        "id": 1086731163,
                        "course_id": "16669",
                        "type": "10",
                        "question": "历史上，南北统一几次？",
                        "options": { "A": "五", "B": "六", "C": "七", "D": "八" },
                        "answer": [],
                        "score": "10.00",
                        "grade_score": 0,
                        "student_answer": ["C"],
                        "options_app": [
                            { "key": "A", "value": "五" },
                            { "key": "B", "value": "六" },
                            { "key": "C", "value": "七" },
                            { "key": "D", "value": "八" }
                        ]
                    },
                    {
                        "id": 649316604,
                        "course_id": "16669",
                        "type": "10",
                        "question": "<p>中国古代南北分裂时间最长的是哪段时间？</p>",
                        "options": { "A": "<p>汉代</p>", "B": "<p>东晋十六国南北朝</p>" },
                        "answer": [],
                        "score": "10.00",
                        "grade_score": "10.00",
                        "student_answer": ["B"],
                        "options_app": [
                            { "key": "A", "value": "<p>汉代</p>" },
                            { "key": "B", "value": "<p>东晋十六国南北朝</p>" }
                        ]
                    },
                    {
                        "id": 993779479,
                        "course_id": "16669",
                        "type": "20",
                        "question": "“唐标铁柱”说的是唐朝统一南方并且安定南方的一个重要举措",
                        "options": { "A": "正确", "B": "错误" },
                        "answer": [],
                        "score": "10.00",
                        "grade_score": "10.00",
                        "student_answer": ["A"],
                        "options_app": [
                            { "key": "A", "value": "正确" },
                            { "key": "B", "value": "错误" }
                        ]
                    },
                    {
                        "id": 434730056,
                        "course_id": "16669",
                        "type": "20",
                        "question": "“元跨革囊”当时元朝的版图空前广大，一直扩大到了现在印度尼西亚的土地",
                        "options": { "A": "正确", "B": "错误" },
                        "answer": [],
                        "score": "10.00",
                        "grade_score": "10.00",
                        "student_answer": ["B"],
                        "options_app": [
                            { "key": "A", "value": "正确" },
                            { "key": "B", "value": "错误" }
                        ]
                    },
                    {
                        "id": 1179880071,
                        "course_id": "16669",
                        "type": "10",
                        "question": "下列不属于南方建筑特色的是",
                        "options": { "A": "吊脚楼", "B": "四合院", "C": "骑楼", "D": "竹楼" },
                        "answer": [],
                        "score": "10.00",
                        "grade_score": 0,
                        "student_answer": ["D"],
                        "options_app": [
                            { "key": "A", "value": "吊脚楼" },
                            { "key": "B", "value": "四合院" },
                            { "key": "C", "value": "骑楼" },
                            { "key": "D", "value": "竹楼" }
                        ]
                    },
                    {
                        "id": 604054520,
                        "course_id": "16669",
                        "type": "10",
                        "question": "“白玉长堤路，乌篷不划船”，坐着本地的乌篷船，沿着长长的古道航行，这句话描写的地方可能是",
                        "options": { "A": "天津市", "B": "塔里木河下游", "C": "浙江绍兴", "D": "山东临沂" },
                        "answer": [],
                        "score": "10.00",
                        "grade_score": 0,
                        "student_answer": ["B"],
                        "options_app": [
                            { "key": "A", "value": "天津市" },
                            { "key": "B", "value": "塔里木河下游" },
                            { "key": "C", "value": "浙江绍兴" },
                            { "key": "D", "value": "山东临沂" }
                        ]
                    },
                    {
                        "id": 838784495,
                        "course_id": "16669",
                        "type": "20",
                        "question": "魏晋户口下降的原因在于魏晋时期封建大土地所有制的发展，使大量人口沦为私家的佃客。",
                        "options": { "A": "正确", "B": "错误" },
                        "answer": [],
                        "score": "10.00",
                        "grade_score": "10.00",
                        "student_answer": ["A"],
                        "options_app": [
                            { "key": "A", "value": "正确" },
                            { "key": "B", "value": "错误" }
                        ]
                    }
                ],
                "task": {
                    "name": "第2讲测试",
                    "answer_hint": "1",
                    "allow_view_score": 1,
                    "allow_view_paper": 1,
                    "answer_review": "0",
                    "_type": "10",
                    "type": "测验",
                    "course_title": "2026年秋季学期",
                    "student": "xxx",
                    "dotime": "2026-10-08 19:15:09",
                    "score": "70.00"
                }
            }
        });

        let raw_bytes = serde_json::to_vec(&json_data).unwrap();
        let details = parse_exam_view_details(&raw_bytes).unwrap();

        // 3. 验证题目总数与得分汇总
        assert_eq!(details.questions.len(), 10);
        assert_eq!(details.grade_score, Some(70.0));
        assert_eq!(details.total_score, Some(100.0));
        assert_eq!(details.task_title.as_deref(), Some("第2讲测试"));

        // 4. 验证满分题目被录入为标准答案（共7道题）
        assert_eq!(details.answers.len(), 7);
        assert_eq!(details.answers.get("1936609374"), Some(&vec!["南宋汪元量".into()]));
        assert_eq!(details.answers.get("1364977843"), Some(&vec!["南冠是汉人，北风是蒙古人".into()]));
        assert_eq!(details.answers.get("368453321"), Some(&vec!["项羽".into()]));
        assert_eq!(details.answers.get("649316604"), Some(&vec!["东晋十六国南北朝".into()]));
        assert_eq!(details.answers.get("993779479"), Some(&vec!["正确".into()]));
        assert_eq!(details.answers.get("434730056"), Some(&vec!["错误".into()]));
        assert_eq!(details.answers.get("838784495"), Some(&vec!["正确".into()]));

        // 5. 核心断言：未得分的错题（1086731163, 1179880071, 604054520）绝对不可被当作正确答案！
        assert_eq!(details.answers.get("1086731163"), None);
        assert_eq!(details.answers.get("1179880071"), None);
        assert_eq!(details.answers.get("604054520"), None);

        // 6. 验证错误选项被精准捕获为 wrong_answers 和排除评价
        assert_eq!(details.wrong_answers.len(), 3);
        assert_eq!(details.wrong_answers.get("1086731163"), Some(&vec!["C".into()]));
        assert_eq!(details.wrong_answers.get("1179880071"), Some(&vec!["D".into()]));
        assert_eq!(details.wrong_answers.get("604054520"), Some(&vec!["B".into()]));

        assert!(details.reviews.iter().any(|r| r.question_id == "1086731163" && r.message.contains("排除错误选项")));
        assert!(details.reviews.iter().any(|r| r.question_id == "1179880071" && r.message.contains("排除错误选项")));
        assert!(details.reviews.iter().any(|r| r.question_id == "604054520" && r.message.contains("排除错误选项")));

        // 7. 验证全部10道题的学生实际作答被完整记录
        assert_eq!(details.student_answers.len(), 10);
        assert_eq!(details.student_answers.get("1086731163"), Some(&vec!["C".into()]));
        assert_eq!(details.student_answers.get("1936609374"), Some(&vec!["C".into()]));

        // 8. 录入题库验证：错题不录入为 correct_answers，而是标记为 is_correct = false
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("quiz_qa_bank.db");
        let qa_db = super::super::db::QaDatabase::open(&db_path).await.unwrap();
        record_passed_quiz_with_details(
            &qa_db,
            "1809008735",
            "1243266098%23%23anchor1086731163",
            &details.questions,
            &details.answers,
            &details.wrong_answers,
            Some("2026年秋季学期"),
        ).await.unwrap();

        let bank = qa_db.load_all_bank_questions().await.unwrap();
        // 确认 key 用的是干净的 1243266098
        let q4_key = bank_key("1243266098", "1086731163");
        let q4_record = bank.get(&q4_key).expect("Q4 应存在于题库");
        assert!(q4_record.correct_answers.is_empty(), "Q4 的正确答案必须为空，绝不能包含错误答案 C");
        assert!(q4_record.answers.iter().any(|a| !a.is_correct && a.values.contains(&serde_json::Value::String("C".into()))), "Q4 必须有 is_correct = false 的 C 选项记录");

        let q1_key = bank_key("1243266098", "1936609374");
        let q1_record = bank.get(&q1_key).expect("Q1 应存在于题库");
        assert_eq!(q1_record.correct_answers, vec!["南宋汪元量".to_string()]);
        assert!(q1_record.answers.iter().any(|a| a.is_correct));
    }

    #[tokio::test]
    async fn quiz_qa_bank_sqlite_and_rig_in_memory_rag_flow() {
        use tempfile::tempdir;
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("quiz_qa_bank.db");

        let db = super::super::db::QaDatabase::open(&db_path).await.expect("初始化题库 SQLite 成功");

        let q1 = LocalBankQuestion {
            cid: "cid_szu".into(),
            course_name: Some("深大概况".into()),
            tid: "tid_szu".into(),
            task_name: Some("测试1".into()),
            question_id: "q_sqlite_1".into(),
            question_type: "single".into(),
            stem: Some("深圳大学建校于哪一年？".into()),
            options: Some(vec![
                QaUploadOption { id: "A".into(), text: "1980年".into() },
                QaUploadOption { id: "B".into(), text: "1983年".into() },
            ]),
            blanks: 0,
            answers: vec![],
            correct_answers: vec!["B".into()],
            images: Vec::new(),
            uploaded: false,
            updated_at_ms: chrono::Utc::now().timestamp_millis(),
        };

        let q2 = LocalBankQuestion {
            cid: "cid_math".into(),
            course_name: Some("高等数学".into()),
            tid: "tid_math".into(),
            task_name: Some("测试2".into()),
            question_id: "q_sqlite_2".into(),
            question_type: "single".into(),
            stem: Some("高等数学中拉格朗日中值定理的结论是？".into()),
            options: Some(vec![
                QaUploadOption { id: "A".into(), text: "f(b)-f(a)=f'(ξ)(b-a)".into() },
                QaUploadOption { id: "B".into(), text: "f'(ξ)=0".into() },
            ]),
            blanks: 0,
            answers: vec![],
            correct_answers: vec!["A".into()],
            images: Vec::new(),
            uploaded: false,
            updated_at_ms: chrono::Utc::now().timestamp_millis(),
        };

        db.upsert_bank_question(&q1, Some("cid_szu"), Some("tid_szu")).await.unwrap();
        db.upsert_bank_question(&q2, Some("cid_math"), Some("tid_math")).await.unwrap();

        // 验证构建 Rig In-Memory 向量库并检索
        let store = db.build_in_memory_rag_store(None, None).await.unwrap();
        assert_eq!(store.len(), 2);

        let matches = query_rag_candidates(&store, "深大哪一年建校", 3, 0.15);
        assert!(!matches.is_empty());
        assert_eq!(matches[0].1.question_id, "q_sqlite_1");
        assert_eq!(matches[0].1.answers, vec!["B".to_string()]);
    }

    #[tokio::test]
    async fn standard_answers_eliminate_exclusions_and_upload_payload_omits_wrong_answers() {
        use tempfile::tempdir;
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("quiz_qa_bank.db");
        let qa_db = super::super::db::QaDatabase::open(&db_path).await.unwrap();

        let q1 = Question {
            id: "101".into(),
            text: "单选题测试".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "选项A".into() },
                OptionItem { id: "B".into(), text: "选项B".into() },
                OptionItem { id: "C".into(), text: "选项C".into() },
                OptionItem { id: "D".into(), text: "选项D".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        };

        // 阶段 1：最初未通过，仅有错误选项 C 和 D 被排除
        let answers_empty = Answers::new();
        let mut wrong_initial = Answers::new();
        wrong_initial.insert("101".into(), vec!["C".into(), "D".into()]);

        record_passed_quiz_with_details(
            &qa_db,
            "cid_1",
            "tid_1",
            &[q1.clone()],
            &answers_empty,
            &wrong_initial,
            Some("测试课程"),
        ).await.unwrap();

        let bank1 = qa_db.load_all_bank_questions().await.unwrap();
        let q1_key = bank_key("tid_1", "101");
        let item1 = bank1.get(&q1_key).unwrap();
        assert!(item1.correct_answers.is_empty());
        // 应该有 2 个 is_correct = false 的记录
        assert_eq!(item1.answers.len(), 2);
        assert!(item1.answers.iter().all(|a| !a.is_correct));

        // 生成上传 payload 时，未确定正确答案时应上传 wrong_answers
        let upload_q1 = build_upload_question_from_local_bank(item1, &mut UploadContext::new());
        assert_eq!(upload_q1.correct_answers, None);
        assert_eq!(upload_q1.wrong_answers, Some(vec!["C".into(), "D".into()]));

        // 阶段 2：通过官方 API 获得了标准答案 "B"
        let mut answers_correct = Answers::new();
        answers_correct.insert("101".into(), vec!["选项B".into()]);
        // 即使传入了历史排除项，也必须被自动清除，不再保存
        let mut wrong_later = Answers::new();
        wrong_later.insert("101".into(), vec!["C".into()]);

        record_passed_quiz_with_details(
            &qa_db,
            "cid_1",
            "tid_1",
            &[q1.clone()],
            &answers_correct,
            &wrong_later,
            Some("测试课程"),
        ).await.unwrap();

        let bank2 = qa_db.load_all_bank_questions().await.unwrap();
        let item2 = bank2.get(&q1_key).unwrap();
        assert_eq!(item2.correct_answers, vec!["选项B".to_string()]);
        // 规范要求 1：标准答案确定后，排除答案不用再存！answers 中只应包含 is_correct = true
        assert_eq!(item2.answers.len(), 1);
        assert!(item2.answers[0].is_correct);
        assert_eq!(item2.answers[0].values, vec![serde_json::Value::String("B".into())]);

        // 生成上传 payload 时，已确定正确答案时 wrong_answers 必须为 None
        let upload_q2 = build_upload_question_from_local_bank(item2, &mut UploadContext::new());
        assert_eq!(upload_q2.correct_answers, Some(vec!["B".into()]));
        assert_eq!(upload_q2.wrong_answers, None);
    }

    #[tokio::test]
    async fn parse_exam_view_with_empty_answers_and_submitted_paper_deduction() {
        use tempfile::tempdir;

        // 模拟真实用户遇到的场景：
        // 1. /exam/view 中 answer: [] 且 student_answer: []
        // 2. 存在最后一次提交快照 SubmittedPaperRecord
        // 3. Q1 满分 (grade_score == score)，推导出标准答案为当时提交的 A
        // 4. Q2 零分 (grade_score == 0)，两选项单选题，当时提交 A，自动排除 A 并推导标准答案为 B

        let q1 = Question {
            id: "226322426".into(),
            text: "<p><span style=\"font-size:29px;\">主张艺术起源于人的内在情感的表现。</span></p>".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "<p>表情说</p>".into() },
                OptionItem { id: "B".into(), text: "<p>再现说</p>".into() },
                OptionItem { id: "C".into(), text: "<p>游戏说</p>".into() },
                OptionItem { id: "D".into(), text: "<p>劳动说</p>".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        };

        let q2 = Question {
            id: "1663712479".into(),
            text: "<p>艺术的本质是主观与客观的辩证统一。</p>".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "正确".into() },
                OptionItem { id: "B".into(), text: "错误".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        };

        let mut sub_answers = Answers::new();
        sub_answers.insert("226322426".into(), vec!["A".into()]);
        sub_answers.insert("1663712479".into(), vec!["B".into()]);

        let submitted = SubmittedPaperRecord {
            cid: "16781".into(),
            tid: "1163945558".into(),
            task_title: Some("第二章测验".into()),
            questions: vec![q1.clone(), q2.clone()],
            answers: sub_answers,
            submitted_at_ms: chrono::Utc::now().timestamp_millis(),
        };

        let exam_view_json = serde_json::json!({
            "code": 1,
            "msg": "",
            "data": {
                "questions": [
                    {
                        "id": 226322426,
                        "course_id": "16781",
                        "type": "10",
                        "question": "<p><span style=\"font-size:29px;font-family:微软雅黑;color:#111111\"><span style=\"font-family: 微软雅黑; color: #111111; font-size: 16px;\"></span><span style=\"font-family: 微软雅黑; color: #111111; font-size: 16px;\">“” ，主张艺术起源于人的内在情感的表现。</span></span></p>",
                        "level": "20",
                        "options": {
                            "A": "<p>表情说</p>",
                            "B": "<p>再现说</p>",
                            "C": "<p>游戏说</p>",
                            "D": "<p>劳动说</p>"
                        },
                        "answer": [],
                        "tips": "",
                        "parent": 1163945558,
                        "is_subjective": 0,
                        "level_text": "中",
                        "type_text": "单选题",
                        "score": "20.00",
                        "corrector_id": -1,
                        "grade_score": "20.00",
                        "memo": "",
                        "student_answer": [],
                        "options_app": [
                            { "key": "A", "value": "<p>表情说</p>" },
                            { "key": "B", "value": "<p>再现说</p>" },
                            { "key": "C", "value": "<p>游戏说</p>" },
                            { "key": "D", "value": "<p>劳动说</p>" }
                        ]
                    },
                    {
                        "id": 1663712479,
                        "course_id": "16781",
                        "type": "20",
                        "question": "<p>艺术的本质是主观与客观的辩证统一。</p>",
                        "options": {
                            "A": "正确",
                            "B": "错误"
                        },
                        "answer": [],
                        "score": "20.00",
                        "grade_score": "0.00",
                        "student_answer": [],
                        "options_app": [
                            { "key": "A", "value": "正确" },
                            { "key": "B", "value": "错误" }
                        ]
                    }
                ],
                "task": {
                    "name": "第二章测验",
                    "answer_hint": "0",
                    "allow_view_score": 1,
                    "allow_view_paper": 1,
                    "answer_review": "0",
                    "_type": "10",
                    "type": "测验",
                    "course_title": "2026秋季学期",
                    "student": "xxx",
                    "dotime": "2026-09-01 23:40:35",
                    "score": "20.00"
                }
            }
        });

        let details = parse_exam_view_json_details_with_submitted(&exam_view_json, Some(&submitted))
            .expect("解析成功");

        // 验证 Q1 成功结合提交作答推导出标准答案为表情说（对应选项 A）
        assert_eq!(details.answers.get("226322426"), Some(&vec!["表情说".into()]));
        assert_eq!(details.student_answers.get("226322426"), Some(&vec!["A".into()]));

        // 验证 Q2 得 0 分，排除当时选的 B (错误)，因为是判断题，自动推导 A (正确) 为标准答案！
        assert_eq!(details.answers.get("1663712479"), Some(&vec!["正确".into()]));
        assert_eq!(details.student_answers.get("1663712479"), Some(&vec!["B".into()]));

        // 验证使用 Toasty ORM 存储与读取
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("toasty_quiz_qa_bank.db");
        let qa_db = super::super::db::QaDatabase::open(&db_path).await.expect("打开 Toasty 数据库成功");

        // 保存提交快照
        qa_db.save_submitted_paper(&submitted).await.expect("保存提交试卷成功");
        let queried_sub = qa_db.get_submitted_paper(Some("16781"), "1163945558").await.unwrap().expect("查到记录");
        assert_eq!(queried_sub.questions.len(), 2);
        assert_eq!(queried_sub.answers.get("226322426"), Some(&vec!["A".into()]));

        // 录入题库题目到 Toasty
        let b_q = LocalBankQuestion {
            cid: "16781".into(),
            course_name: Some("2026秋季学期".into()),
            tid: "1163945558".into(),
            task_name: Some("第二章测验".into()),
            question_id: "226322426".into(),
            question_type: "single".into(),
            stem: Some("主张艺术起源于人的内在情感的表现。".into()),
            options: Some(vec![
                QaUploadOption { id: "A".into(), text: "表情说".into() },
                QaUploadOption { id: "B".into(), text: "再现说".into() },
            ]),
            blanks: 0,
            answers: vec![],
            correct_answers: vec!["表情说".into()],
            images: Vec::new(),
            uploaded: false,
            updated_at_ms: chrono::Utc::now().timestamp_millis(),
        };
        qa_db.upsert_bank_question(&b_q, Some("16781"), Some("1163945558")).await.expect("录入题目成功");

        let total = qa_db.count_questions().await.expect("统计题数成功");
        assert_eq!(total, 1);

        let bank = qa_db.load_all_bank_questions().await.expect("加载题目成功");
        assert!(bank.contains_key("1163945558:226322426"));
    }

    /// 只有整卷总分可得、且题目没有逐题评分/正确标记时：
    /// 满分/零分可以推断，中间分不猜，避免污染题库。
    fn total_score_only_exam_view(earned: &str, full: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "code": 1,
            "data": {
                "questions": [
                    {
                        "id": 111,
                        "type": "10",
                        "question": "单选题一",
                        "options": { "A": "甲", "B": "乙", "C": "丙", "D": "丁" },
                        "answer": [],
                        "student_answer": ["A"],
                        "options_app": [
                            { "key": "A", "value": "甲" },
                            { "key": "B", "value": "乙" },
                            { "key": "C", "value": "丙" },
                            { "key": "D", "value": "丁" }
                        ]
                    },
                    {
                        "id": 222,
                        "type": "10",
                        "question": "单选题二",
                        "options": { "A": "丙", "B": "丁", "C": "戊", "D": "己" },
                        "answer": [],
                        "student_answer": ["B"],
                        "options_app": [
                            { "key": "A", "value": "丙" },
                            { "key": "B", "value": "丁" },
                            { "key": "C", "value": "戊" },
                            { "key": "D", "value": "己" }
                        ]
                    }
                ],
                "task": {
                    "name": "总分推断测试",
                    "score": earned,
                    "total_score": full
                }
            }
        })
    }

    fn total_score_only_submitted() -> SubmittedPaperRecord {
        let q1 = Question {
            id: "111".into(),
            text: "单选题一".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "甲".into() },
                OptionItem { id: "B".into(), text: "乙".into() },
                OptionItem { id: "C".into(), text: "丙".into() },
                OptionItem { id: "D".into(), text: "丁".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        };
        let q2 = Question {
            id: "222".into(),
            text: "单选题二".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "丙".into() },
                OptionItem { id: "B".into(), text: "丁".into() },
                OptionItem { id: "C".into(), text: "戊".into() },
                OptionItem { id: "D".into(), text: "己".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        };
        let mut answers = Answers::new();
        answers.insert("111".into(), vec!["A".into()]);
        answers.insert("222".into(), vec!["B".into()]);
        SubmittedPaperRecord {
            cid: "16781".into(),
            tid: "1163945558".into(),
            task_title: Some("总分推断测试".into()),
            questions: vec![q1, q2],
            answers,
            submitted_at_ms: 1_700_000_000_000,
        }
    }

    #[test]
    fn score_without_questions_requires_full_marks_to_use_snapshot() {
        let submitted = total_score_only_submitted();
        let parse = |score| {
            let data = serde_json::json!({"data":{"task":{"score":score,"total_score":20}}});
            parse_exam_view_json_details_with_submitted(&data, Some(&submitted))
        };
        assert!(parse(15).is_none());
        let details = parse(20).unwrap();
        assert_eq!(details.answers["111"], ["甲"]);
        assert_eq!(details.answers["222"], ["丁"]);
    }

    #[test]
    fn parse_exam_view_total_score_only_full_marks_all_submitted_answers_correct() {
        let mut json_data = total_score_only_exam_view("20.00", serde_json::json!(20));
        for question in json_data["data"]["questions"].as_array_mut().unwrap() {
            question["student_answer"] = serde_json::json!([]);
        }
        let submitted = total_score_only_submitted();

        let details = parse_exam_view_json_details_with_submitted(&json_data, Some(&submitted))
            .expect("解析成功");

        assert_eq!(details.grade_score, Some(20.0));
        assert_eq!(details.total_score, Some(20.0));
        assert_eq!(details.answers.len(), 2);
        assert_eq!(details.answers.get("111"), Some(&vec!["甲".into()]));
        assert_eq!(details.answers.get("222"), Some(&vec!["丁".into()]));
        assert!(details.wrong_answers.is_empty());
    }

    #[test]
    fn parse_exam_view_total_score_only_zero_score_marks_all_submitted_answers_wrong() {
        let json_data = total_score_only_exam_view("0", serde_json::json!(20));
        let submitted = total_score_only_submitted();

        let details = parse_exam_view_json_details_with_submitted(&json_data, Some(&submitted))
            .expect("解析成功");

        assert_eq!(details.grade_score, Some(0.0));
        assert_eq!(details.total_score, Some(20.0));
        assert!(details.answers.is_empty());
        assert_eq!(details.wrong_answers.len(), 2);
        assert_eq!(details.wrong_answers.get("111"), Some(&vec!["A".into()]));
        assert_eq!(details.wrong_answers.get("222"), Some(&vec!["B".into()]));
    }

    #[test]
    fn parse_exam_view_total_score_only_mid_score_does_not_guess() {
        let json_data = total_score_only_exam_view("12", serde_json::json!(20));
        let submitted = total_score_only_submitted();

        let details = parse_exam_view_json_details_with_submitted(&json_data, Some(&submitted))
            .expect("解析成功");

        assert_eq!(details.grade_score, Some(12.0));
        assert_eq!(details.total_score, Some(20.0));
        assert!(details.answers.is_empty());
        assert!(details.wrong_answers.is_empty());
        // 学生作答仍保留，供 UI 展示
        assert_eq!(details.student_answers.len(), 2);
    }

    #[tokio::test]
    async fn upload_response_rewrites_temp_ids_and_keeps_official_refs_on_rebuild() {
        use tempfile::tempdir;
        let dir = tempdir().unwrap();
        let db = super::super::db::QaDatabase::open(&dir.path().join("bank.db"))
            .await
            .expect("初始化题库");

        let mut local = LocalBankQuestion {
            cid: "c1".into(),
            course_name: None,
            tid: "t1".into(),
            task_name: None,
            question_id: "q1".into(),
            question_type: "single".into(),
            stem: Some("如图 ![图](#<1>) 求面积".into()),
            options: Some(vec![
                QaUploadOption { id: "A".into(), text: "![选项图](#<1>)".into() },
                QaUploadOption { id: "B".into(), text: "选项B".into() },
            ]),
            blanks: 0,
            answers: vec![],
            correct_answers: vec!["A".into()],
            images: vec![BankImage {
                pic_id: "1".into(),
                url: "https://a.com/1.png".into(),
            }],
            uploaded: false,
            updated_at_ms: 1,
        };
        db.upsert_bank_question(&local, Some("c1"), Some("t1"))
            .await
            .unwrap();

        let response = QaBatchUploadResponse {
            ok: true,
            error: None,
            questions: vec![QaQuestion {
                id: Some(1),
                tid: Some("t1".into()),
                question_id: Some("q1".into()),
                question_type: Some("single".into()),
                stem: Some("如图 ![图](#<pic_uuid>) 求面积".into()),
                stem_hash: None,
                options: Some(vec![
                    QaOption { id: "A".into(), text: "![选项图](#<pic_uuid>)".into() },
                    QaOption { id: "B".into(), text: "选项B".into() },
                ]),
                answers: vec![],
                images: vec![],
                stem_embedding: None,
            }],
            images: vec![QaImage {
                pic_id: "pic_uuid".into(),
                url: "https://a.com/1.png".into(),
            }],
        };
        let applied =
            apply_upload_response_to_bank(&db, "t1", &response, &["q1".to_string()]).await;
        assert_eq!(applied, 1);

        let bank = db.load_all_bank_questions().await.unwrap();
        let stored = bank.get("t1:q1").unwrap();
        assert_eq!(
            stored.stem.as_deref(),
            Some("如图 ![图](#<pic_uuid>) 求面积")
        );
        assert!(stored.uploaded);
        assert_eq!(
            stored.images,
            vec![BankImage {
                pic_id: "pic_uuid".into(),
                url: "https://a.com/1.png".into(),
            }]
        );
        assert_eq!(stored.correct_answers, vec!["A".to_string()]);

        // 重建题库仍用本地 temp 引用；内容一致时必须保留正式 pic_id 与上传状态。
        local.uploaded = false;
        local.updated_at_ms = 2;
        db.upsert_bank_question(&local, Some("c1"), Some("t1"))
            .await
            .unwrap();
        let bank = db.load_all_bank_questions().await.unwrap();
        let stored = bank.get("t1:q1").unwrap();
        assert!(stored.stem.as_deref().unwrap().contains("#<pic_uuid>"));
        assert_eq!(stored.images[0].pic_id, "pic_uuid");
        assert!(stored.uploaded);

        // 内容变化后应回到未上传状态，并写入新的本地 temp 引用。
        local.stem = Some("如图 ![图](#<1>) 求体积".into());
        local.updated_at_ms = 3;
        db.upsert_bank_question(&local, Some("c1"), Some("t1"))
            .await
            .unwrap();
        let bank = db.load_all_bank_questions().await.unwrap();
        let stored = bank.get("t1:q1").unwrap();
        assert!(stored.stem.as_deref().unwrap().contains("#<1>"));
        assert!(!stored.uploaded);
    }
}
