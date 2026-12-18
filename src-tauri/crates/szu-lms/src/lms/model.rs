use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// 畅课（lms.szu.edu.cn）待办条目，来自 `GET /api/todos` 的 `todo_list`。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Todo {
    /// 课程选课编号（如 202620271150037000307）
    #[serde(default)]
    pub course_code: String,
    /// 课程数字 ID，用于构造任务页面链接
    pub course_id: i64,
    /// 课程名称（如「数据库系统」）
    #[serde(default)]
    pub course_name: String,
    /// 课程类型
    #[serde(default)]
    pub course_type: i64,
    /// 截止时间（ISO 8601 UTC，如 2026-11-03T15:59:00Z）
    #[serde(default)]
    pub end_time: String,
    /// 待办条目 ID，与课程 ID 一起构造任务页面链接
    pub id: i64,
    /// 是否已被锁定（不可再提交）
    #[serde(default)]
    pub is_locked: bool,
    /// 当前账户是否为学生
    #[serde(default)]
    pub is_student: bool,
    /// 前置任务列表
    #[serde(default)]
    pub prerequisites: Vec<Value>,
    /// 待办标题（如「ADVANCED SQL」）
    #[serde(default)]
    pub title: String,
    /// 待办类型（如 homework）
    #[serde(rename = "type", default)]
    pub kind: String,
}

/// 通知正文。不同 `type` 的通知 payload 字段不同，这里保留常见字段，
/// 其余字段放进 `extra` 以免丢失。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub struct NotificationPayload {
    /// 活动 ID（作业/资料类通知）
    #[serde(default)]
    pub activity_id: Option<i64>,
    /// 活动标题（如「第五次作业」）
    #[serde(default)]
    pub activity_title: Option<String>,
    /// 活动类型（如 homework、material）
    #[serde(default)]
    pub activity_type: Option<String>,
    /// 课程数字 ID
    #[serde(default)]
    pub course_id: Option<i64>,
    /// 课程名称
    #[serde(default)]
    pub course_name: Option<String>,
    /// 通知对应内容的创建时间
    #[serde(default)]
    pub created_at: Option<String>,
    /// 截止时间
    #[serde(default)]
    pub end_time: Option<String>,
    /// 作业 ID（作业类通知）
    #[serde(default)]
    pub homework_id: Option<i64>,
    /// 作业标题（作业类通知）
    #[serde(default)]
    pub homework_title: Option<String>,
    /// 提交关闭时间
    #[serde(default)]
    pub submit_closed_time: Option<String>,
    /// 开始时间（资料发布类通知）
    #[serde(default)]
    pub start_time: Option<String>,
    /// 关联附件列表
    #[serde(default)]
    pub uploads: Vec<Value>,
    /// 其余未建模字段
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl NotificationPayload {
    fn from_wire(value: Option<&Value>) -> Self {
        let Some(map) = value.and_then(Value::as_object) else {
            return Self::default();
        };
        let mut payload = Self {
            activity_id: field_i64(map.get("activity_id")),
            activity_title: field_string(map.get("activity_title")),
            activity_type: field_string(map.get("activity_type")),
            course_id: field_i64(map.get("course_id")),
            course_name: field_string(map.get("course_name")),
            created_at: field_string(map.get("created_at")),
            end_time: field_string(map.get("end_time")),
            homework_id: field_i64(map.get("homework_id")),
            homework_title: field_string(map.get("homework_title")),
            submit_closed_time: field_string(map.get("submit_closed_time")),
            start_time: field_string(map.get("start_time")),
            uploads: map
                .get("uploads")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            extra: BTreeMap::new(),
        };
        const KNOWN: [&str; 12] = [
            "activity_id",
            "activity_title",
            "activity_type",
            "course_id",
            "course_name",
            "created_at",
            "end_time",
            "homework_id",
            "homework_title",
            "submit_closed_time",
            "start_time",
            "uploads",
        ];
        for (key, value) in map {
            if !KNOWN.contains(&key.as_str()) {
                payload.extra.insert(key.clone(), value.clone());
            }
        }
        payload
    }
}

fn field_i64(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn field_string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_i64().is_some_and(|n| n != 0),
        Some(Value::String(text)) => matches!(text.as_str(), "true" | "1"),
        _ => false,
    }
}

impl Notification {
    fn from_wire(value: &Value) -> Option<Self> {
        let map = value.as_object()?;
        let id = match map.get("id")? {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            _ => return None,
        };
        Some(Self {
            id,
            kind: field_string(map.get("type")).unwrap_or_default(),
            top: truthy(map.get("top")),
            timestamp: field_i64(map.get("timestamp")).unwrap_or_default(),
            payload: NotificationPayload::from_wire(map.get("payload")),
            unread: truthy(map.get("unread")),
        })
    }
}

/// 畅课站内通知，来自 `GET /ntf/users/{uid}/notifications`。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Notification {
    /// 通知 ID（如 MongoDB ObjectId）
    pub id: String,
    /// 通知类型（如 homework_expiring、activity_opened）
    #[serde(rename = "type", default)]
    pub kind: String,
    /// 是否置顶
    #[serde(default)]
    pub top: bool,
    /// 通知时间（Unix 毫秒）
    #[serde(default)]
    pub timestamp: i64,
    /// 通知正文
    #[serde(default)]
    pub payload: NotificationPayload,
    /// 是否未读
    #[serde(default)]
    pub unread: bool,
}

/// 通知接口的响应包装。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub struct NotificationsResponse {
    /// 通知列表
    #[serde(default)]
    pub notifications: Vec<Notification>,
    /// 未读通知数
    #[serde(default)]
    pub unread_count: i64,
    /// 解析失败的通知原始条目（保持接口顺序）
    #[serde(default)]
    pub failed_notifications: Vec<Value>,
}

impl NotificationsResponse {
    /// 逐条宽松解析通知响应：单条字段缺失/类型漂移跳过该条，不拖垮整包；
    /// 未读数字允许数字或字符串。
    pub fn from_wire(value: &Value) -> Self {
        let entries = value
            .get("notifications")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut notifications = Vec::new();
        let mut failed_notifications = Vec::new();
        for entry in entries {
            match Notification::from_wire(&entry) {
                Some(notification) => notifications.push(notification),
                None => failed_notifications.push(entry),
            }
        }
        let unread_count = field_i64(value.get("unread_count")).unwrap_or_default();
        Self {
            notifications,
            unread_count,
            failed_notifications,
        }
    }
}

/// 畅课用户资料，从页面内注入的 `globalData` 脚本解析得到。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    /// 用户数字 ID（通知接口路径中的 uid）
    pub uid: i64,
    /// 姓名
    #[serde(default)]
    pub name: String,
    /// 学号
    #[serde(default)]
    pub user_no: String,
}

impl Todo {
    fn from_wire(value: &Value) -> Option<Self> {
        let map = value.as_object()?;
        let id = field_i64(map.get("id"))?;
        Some(Self {
            course_code: field_string(map.get("course_code")).unwrap_or_default(),
            course_id: field_i64(map.get("course_id")).unwrap_or_default(),
            course_name: field_string(map.get("course_name")).unwrap_or_default(),
            course_type: field_i64(map.get("course_type")).unwrap_or_default(),
            end_time: field_string(map.get("end_time")).unwrap_or_default(),
            id,
            is_locked: truthy(map.get("is_locked")),
            is_student: truthy(map.get("is_student")),
            prerequisites: map
                .get("prerequisites")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            title: field_string(map.get("title")).unwrap_or_default(),
            kind: field_string(map.get("type")).unwrap_or_default(),
        })
    }
}

/// 待办接口的响应包装。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub struct TodosResponse {
    /// 待办列表
    #[serde(default)]
    pub todo_list: Vec<Todo>,
    /// 解析失败的待办原始条目（保持接口顺序）
    #[serde(default)]
    pub failed_todos: Vec<Value>,
}

impl TodosResponse {
    /// 逐条宽松解析待办响应：`end_time` 等字段为 null 或类型漂移时仍保留该条，
    /// 连 id 都缺失的坏条目跳过，原始条目随 `failed_todos` 保留。
    pub fn from_wire(value: &Value) -> Self {
        let entries = value
            .get("todo_list")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut todo_list = Vec::new();
        let mut failed_todos = Vec::new();
        for entry in entries {
            match Todo::from_wire(&entry) {
                Some(todo) => todo_list.push(todo),
                None => failed_todos.push(entry),
            }
        }
        Self {
            todo_list,
            failed_todos,
        }
    }
}

/// 本地缓存的一份数据快照（持久化到 state.sqlite）。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Cache {
    /// 用户资料
    #[serde(default)]
    pub profile: Option<Profile>,
    /// 课程待办列表
    #[serde(default)]
    pub todos: Vec<Todo>,
    /// 最近通知列表
    #[serde(default)]
    pub notifications: Vec<Notification>,
    /// 未读通知数
    #[serde(default)]
    pub unread_count: i64,
    /// 解析失败的待办原始条目（调试模式展示）
    #[serde(default)]
    pub failed_todos: Vec<Value>,
    /// 解析失败的通知原始条目（调试模式展示）
    #[serde(default)]
    pub failed_notifications: Vec<Value>,
    /// 拉取时间（Unix 毫秒）
    #[serde(default)]
    pub fetched_at: i64,
}

/// 会话状态：正常 / 需要重新统一认证 / 暂不可用（网络等错误）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// 会话正常
    Ready,
    /// 需要先完成应用统一认证（authserver 会话失效）
    NeedsAuth,
    /// 网络等临时错误，稍后重试
    Unavailable,
}

/// 返回给前端 / MCP 的完整快照。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// 会话状态
    pub session: SessionState,
    /// 状态说明（失败原因等，正常时为空）
    pub message: String,
    /// 用户资料（未建立会话时为空）
    pub profile: Option<Profile>,
    /// 课程待办列表
    pub todos: Vec<Todo>,
    /// 最近通知列表
    pub notifications: Vec<Notification>,
    /// 未读通知数
    pub unread_count: i64,
    /// 解析失败的待办原始条目（调试模式展示）
    pub failed_todos: Vec<Value>,
    /// 解析失败的通知原始条目（调试模式展示）
    pub failed_notifications: Vec<Value>,
    /// 数据拉取时间（Unix 毫秒；未拉取过为空）
    pub fetched_at: Option<i64>,
}
