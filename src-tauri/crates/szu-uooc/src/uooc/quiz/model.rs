use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Yolo,
    Approval,
    #[default]
    Supervised,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    #[default]
    Idle,
    Preparing,
    Generating,
    AwaitingChoice,
    AwaitingApproval,
    Submitting,
    Verifying,
    Passed,
    Failed,
    Manual,
    Disabled,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Single,
    Multiple,
    Text,
    Subjective,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OptionItem {
    pub id: String,
    pub text: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub id: String,
    pub text: String,
    pub kind: Kind,
    pub options: Vec<OptionItem>,
    pub blanks: usize,
    #[serde(default)]
    pub images: Vec<String>,
    /// 官网原始题型代码（如 40 简答 / 50 问答），用于精确判断 read 标记；
    /// None 表示来源未提供代码（旧缓存/手工构造），此时后退到启发式判定。
    #[serde(default)]
    pub question_type_code: Option<String>,
}
pub type Answers = BTreeMap<String, Vec<String>>;

/// 本地题库预匹配的结构化结果（按题号索引）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaMatchInfo {
    /// 是否为准确/锁定匹配（前端据此锁定题目、跳过 AI）
    pub locked: bool,
    /// 匹配置信度 0..1（精确命中为 1.0）
    pub confidence: f64,
    /// 是否精确 ID 命中
    pub exact: bool,
    /// 未锁定模糊匹配的辅助答案证据（供 AI prompt 参考）
    #[serde(default)]
    pub supporting_answers: Vec<String>,
    /// 未锁定模糊匹配的参考题干（供 AI prompt 参考）
    #[serde(default)]
    pub reference_stem: String,
}

/// 未锁定的题库模糊匹配证据，按题注入 AI prompt 作为辅助论据。
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QaMatchEvidence {
    /// 题目 ID，用于在批次内定位对应题目
    pub qid: String,
    /// 题库给出的辅助答案
    pub supporting_answers: Vec<String>,
    /// 题库中相似题目的参考题干
    pub reference_stem: String,
    /// 模糊匹配置信度 0..1
    pub confidence: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub question_id: String,
    pub answers: Vec<String>,
    pub probabilities: BTreeMap<String, f64>,
    pub message: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiSessionEntry {
    pub batch_index: usize,
    pub question_ids: Vec<String>,
    pub question_titles: Vec<String>,
    pub model: String,
    pub prompt: String,
    pub response: String,
    pub answers: BTreeMap<String, Vec<String>>,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuizState {
    pub account_id: String,
    pub cid: String,
    pub task_id: String,
    pub resource_id: String,
    pub title: String,
    pub mode: Mode,
    pub stage: Stage,
    pub revision: u64,
    pub questions: Vec<Question>,
    pub answers: Answers,
    pub reviews: Vec<Review>,
    pub message: String,
    pub gated: bool,
    pub video_complete: bool,
    pub signature: String,
    #[serde(default)]
    pub submission_uncertain: bool,
    pub passed: Vec<String>,
    pub notified: String,
    #[serde(default)]
    pub ai_sessions: Vec<AiSessionEntry>,
    #[serde(default)]
    pub student_answers: Answers,
    /// 官网公布的标准答案（与 `answers`/`student_answers` 中的学生作答分离）。
    #[serde(default)]
    pub correct_answers: Answers,
    /// 官网判定为错误/需要排除的选项。
    #[serde(default)]
    pub wrong_answers: Answers,
    /// 官网逐题判分结果（对/错、得分），仅供已提交试卷展示。
    #[serde(default)]
    pub question_results: BTreeMap<String, super::qa::QuestionOutcome>,
}
pub fn validate_answers(
    questions: &[Question],
    answers: &Answers,
    complete: bool,
) -> Result<(), String> {
    if answers
        .keys()
        .any(|id| !questions.iter().any(|q| &q.id == id))
    {
        return Err("答案中存在未知题目".into());
    }
    for q in questions {
        let empty = vec![];
        let values = answers.get(&q.id).unwrap_or(&empty);
        if !complete && values.is_empty() {
            continue;
        }
        if values.is_empty()
            || values
                .iter()
                .any(|v| v.trim().is_empty() || v.len() > 32000)
        {
            return Err("请填写全部题目的答案".into());
        }
        match q.kind {
            Kind::Text if values.len() != q.blanks => {
                return Err("填写数量与题目空格数量不一致".into())
            }
            Kind::Text | Kind::Subjective => {}
            _ => {
                let unique: std::collections::HashSet<_> = values.iter().collect();
                if unique.len() != values.len()
                    || (q.kind == Kind::Single && values.len() != 1)
                    || values
                        .iter()
                        .any(|id| !q.options.iter().any(|o| &o.id == id))
                {
                    return Err("选择题答案不完整或包含无效选项".into());
                }
            }
        }
    }
    Ok(())
}
