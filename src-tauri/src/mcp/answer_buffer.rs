//! MCP 建议答案缓冲区：外部 Agent 通过 MCP 提交的答案修改先落在这里，
//! 由前端「应用 MCP 修改」模态框逐题确认后才会写进正式答卷缓存。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

pub const BUFFER_EVENT: &str = "uooc-mcp-answer-buffer";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BufferedAnswer {
    pub answer: Vec<String>,
    pub review: Option<szu_uooc::uooc::quiz::model::Review>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BufferSnapshot {
    pub cid: String,
    pub task_id: String,
    pub revision: u64,
    pub updated_at_ms: i64,
    pub answers: BTreeMap<String, Vec<String>>,
    pub reviews: Vec<szu_uooc::uooc::quiz::model::Review>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BufferChangedItem {
    pub question_id: String,
    pub answer: Vec<String>,
    pub review: Option<szu_uooc::uooc::quiz::model::Review>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BufferEvent {
    pub cid: String,
    pub task_id: String,
    pub revision: u64,
    pub replace_existing: bool,
    pub cleared: bool,
    pub changes: Vec<BufferChangedItem>,
}

#[derive(Default)]
struct Store {
    items: BTreeMap<(String, String), (u64, BTreeMap<String, BufferedAnswer>)>,
}

static STORE: OnceLock<Mutex<Store>> = OnceLock::new();

fn store() -> &'static Mutex<Store> {
    STORE.get_or_init(|| Mutex::new(Store::default()))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

pub fn get(cid: &str, task_id: &str) -> Option<BufferSnapshot> {
    let guard = store().lock().unwrap();
    let (revision, items) = guard.items.get(&(cid.to_string(), task_id.to_string()))?;
    Some(BufferSnapshot {
        cid: cid.to_string(),
        task_id: task_id.to_string(),
        revision: *revision,
        updated_at_ms: now_ms(),
        answers: items
            .iter()
            .map(|(qid, item)| (qid.clone(), item.answer.clone()))
            .collect(),
        reviews: items.iter().filter_map(|(_, item)| item.review.clone()).collect(),
    })
}

pub fn all() -> Vec<BufferSnapshot> {
    let guard = store().lock().unwrap();
    guard
        .items
        .iter()
        .map(|((cid, task_id), (revision, items))| BufferSnapshot {
            cid: cid.clone(),
            task_id: task_id.clone(),
            revision: *revision,
            updated_at_ms: now_ms(),
            answers: items
                .iter()
                .map(|(qid, item)| (qid.clone(), item.answer.clone()))
                .collect(),
            reviews: items.iter().filter_map(|(_, item)| item.review.clone()).collect(),
        })
        .collect()
}

/// 按题号增量合并一次 MCP 建议；返回本次变更项与自增后的 revision。
pub fn propose(
    cid: &str,
    task_id: &str,
    answers: BTreeMap<String, Vec<String>>,
    reviews: Vec<szu_uooc::uooc::quiz::model::Review>,
    replace_existing: bool,
) -> (u64, Vec<BufferChangedItem>, usize) {
    let review_by_qid: BTreeMap<String, szu_uooc::uooc::quiz::model::Review> = reviews
        .into_iter()
        .map(|r| (r.question_id.clone(), r))
        .collect();
    let mut guard = store().lock().unwrap();
    let key = (cid.to_string(), task_id.to_string());
    let entry = guard
        .items
        .entry(key)
        .or_insert_with(|| (0, BTreeMap::new()));
    if replace_existing {
        entry.1.clear();
    }
    entry.0 = entry.0.wrapping_add(1);
    let mut changes = Vec::new();
    let changed_count = answers.len();
    for (qid, answer) in answers {
        let review = review_by_qid.get(&qid).cloned();
        entry.1.insert(
            qid.clone(),
            BufferedAnswer {
                answer: answer.clone(),
                review: review.clone(),
            },
        );
        changes.push(BufferChangedItem {
            question_id: qid,
            answer,
            review,
        });
    }
    (entry.0, changes, changed_count)
}

pub fn clear(cid: &str, task_id: &str) -> bool {
    store()
        .lock()
        .unwrap()
        .items
        .remove(&(cid.to_string(), task_id.to_string()))
        .is_some()
}
