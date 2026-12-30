use super::{
    catalog::{invalid, validate_scope},
    model::{Course, Snapshot},
    protocol::Result,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Official,
    StudentReport,
    Other,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewSource {
    /// 公开来源的标题（至多 100 字）。
    pub title: String,
    /// 不含登录凭据的公开 HTTP(S) 链接。
    pub url: String,
    /// 官方材料、学生个体反馈或其他公开材料。
    pub kind: SourceKind,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Review {
    /// 至多 300 字纯文本，区分官方事实与学生体验；不要写入个人联系方式。
    pub summary: String,
    /// 至多 5 条可核对的公开来源；没有来源时必须标记证据不足。
    pub sources: Vec<ReviewSource>,
    /// 来源不足、身份不明或尚无法确认时置为 true。
    pub insufficient_evidence: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClassReview {
    pub code: String,
    pub teacher: String,
    pub review: Review,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Reviews {
    pub groups: BTreeMap<String, Review>,
    pub classes: BTreeMap<String, ClassReview>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewChange {
    Set { review: Review },
    Clear,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "target", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewUpdate {
    Group {
        /// 原样回传查询中的 groupId，即学校课程号。
        #[serde(rename = "groupId")]
        group_id: String,
        /// 设置或明确清除这一目标的评价。
        change: ReviewChange,
    },
    Class {
        /// 查询返回的教学班 ID。
        id: String,
        /// 原样回传学校课程号。
        code: String,
        /// 原样回传该班当前教师。
        teacher: String,
        /// 设置或明确清除这一目标的评价。
        change: ReviewChange,
    },
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewUpdates {
    /// 课程查询返回的当前工作区标识。
    pub scope: String,
    /// 课程查询返回的批次代码。
    pub batch: String,
    /// 每次 1 至 500 个不同目标，原子更新；未列出的目标不变。
    pub updates: Vec<ReviewUpdate>,
}

fn valid_text(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= max && !text.chars().any(char::is_control)
}

fn valid_link(raw: &str) -> bool {
    use szu_core::resource_proxy::{ResourceAccess, validate_url};
    valid_text(raw, 2048) && validate_url(raw, ResourceAccess::Public).is_ok()
}

impl ReviewChange {
    fn into_review(self) -> Result<Option<Review>> {
        let Self::Set { review } = self else {
            return Ok(None);
        };
        if !valid_text(&review.summary, 300)
            || review.sources.len() > 5
            || (review.sources.is_empty() && !review.insufficient_evidence)
            || review
                .sources
                .iter()
                .any(|source| !valid_text(&source.title, 100) || !valid_link(&source.url))
        {
            return Err(invalid(
                "评价须为不超过 300 字的单行文本，附有效公开来源或注明证据不足",
            ));
        }
        Ok(Some(review))
    }
}

impl Reviews {
    pub(super) fn class_review(&self, c: &Course) -> Option<&Review> {
        self.classes
            .get(&c.id)
            .filter(|record| record.code == c.code && record.teacher == c.teacher)
            .map(|record| &record.review)
    }

    pub(super) fn apply(
        state: &Snapshot,
        request: ReviewUpdates,
        courses: &[Course],
    ) -> Result<Self> {
        validate_scope(state, &request.scope, &request.batch)?;
        if request.updates.is_empty() || request.updates.len() > 500 {
            return Err(invalid("每次须更新 1 至 500 条评价"));
        }
        let known_groups: HashSet<_> = courses.iter().map(|c| c.code.as_str()).collect();
        let known_classes: HashMap<_, _> = courses.iter().map(|c| (c.id.as_str(), c)).collect();
        let mut groups = HashSet::new();
        let mut classes = HashSet::new();
        let mut next = state.catalog_prefs.reviews.clone();
        for update in request.updates {
            match update {
                ReviewUpdate::Group { group_id, change } => {
                    if group_id.trim().is_empty()
                        || !known_groups.contains(group_id.as_str())
                        || !groups.insert(group_id.clone())
                    {
                        return Err(invalid("课程组重复或未查询，请重新查询"));
                    }
                    match change.into_review()? {
                        Some(review) => {
                            next.groups.insert(group_id, review);
                        }
                        None => {
                            next.groups.remove(&group_id);
                        }
                    }
                }
                ReviewUpdate::Class {
                    id,
                    code,
                    teacher,
                    change,
                } => {
                    if id.trim().is_empty()
                        || code.trim().is_empty()
                        || teacher.trim().is_empty()
                        || !classes.insert(id.clone())
                        || !known_classes
                            .get(id.as_str())
                            .is_some_and(|c| c.code == code && c.teacher == teacher)
                    {
                        return Err(invalid("教学班重复、未查询或教师已变化，请重新查询"));
                    }
                    match change.into_review()? {
                        Some(review) => {
                            next.classes.insert(
                                id,
                                ClassReview {
                                    code,
                                    teacher,
                                    review,
                                },
                            );
                        }
                        None => {
                            next.classes.remove(&id);
                        }
                    }
                }
            }
        }
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn setup() -> (Snapshot, Vec<Course>) {
        let mut state = Snapshot::default();
        state.context.batch = "batch".into();
        let rows = ["A", "B"]
            .into_iter()
            .map(|code| Course {
                id: format!("class-{code}"),
                code: code.into(),
                name: "同名课程".into(),
                teacher: "教师".into(),
                ..Default::default()
            })
            .collect();
        (state, rows)
    }

    fn request(state: &Snapshot, updates: serde_json::Value) -> ReviewUpdates {
        serde_json::from_value(
            json!({"scope": state.catalog_prefs.scope, "batch": "batch", "updates": updates}),
        )
        .unwrap()
    }

    #[test]
    fn updates_and_clears_exact_targets_independently() {
        let (mut state, mut rows) = setup();
        let review = json!({"summary":"暂无可靠反馈", "sources":[], "insufficientEvidence":true});
        let updates = request(
            &state,
            json!([
                {"target":"group","groupId":"A","change":{"action":"set","review":review}},
                {"target":"class","id":"class-A","code":"A","teacher":"教师","change":{"action":"set","review":review}}
            ]),
        );
        state.catalog_prefs.reviews = Reviews::apply(&state, updates, &rows).unwrap();
        assert!(state.catalog_prefs.reviews.groups.contains_key("A"));
        assert!(!state.catalog_prefs.reviews.groups.contains_key("B"));
        assert!(state.catalog_prefs.reviews.class_review(&rows[0]).is_some());
        rows[0].teacher = "新教师".into();
        assert!(state.catalog_prefs.reviews.class_review(&rows[0]).is_none());
        let updates = request(
            &state,
            json!([{"target":"group","groupId":"A","change":{"action":"clear"}}]),
        );
        let next = Reviews::apply(&state, updates, &rows).unwrap();
        assert!(next.groups.is_empty());
        assert_eq!(next.classes.len(), 1);
    }

    #[test]
    fn rejects_unsafe_or_stale_updates() {
        let (state, rows) = setup();
        let a = json!({"target":"group","groupId":"A","change":{"action":"clear"}});
        let wrong_teacher = json!({"target":"class","id":"class-A","code":"A","teacher":"同名课程","change":{"action":"clear"}});
        assert!(Reviews::apply(&state, request(&state, json!([a, wrong_teacher])), &rows).is_err());
        assert!(Reviews::apply(&state, request(&state, json!([a, a])), &rows).is_err());
        let mut stale = request(&state, json!([a]));
        stale.scope = "old".into();
        assert!(Reviews::apply(&state, stale, &rows).is_err());
        assert!(!valid_link("javascript:alert(1)"));
        assert!(!valid_link("https://user@example.org/"));
        assert!(!valid_link("http://127.0.0.1/source"));
        assert!(valid_link("https://www.szu.edu.cn/source"));
    }

    #[test]
    fn review_requires_sources_or_an_explicit_evidence_gap() {
        let (state, rows) = setup();
        let updates = |sources| {
            request(
                &state,
                json!([{
                    "target": "group", "groupId": "A", "change": {
                        "action": "set", "review": {
                            "summary": "学校大纲列出课程主题", "sources": sources, "insufficientEvidence": false
                        }
                    }
                }]),
            )
        };
        assert!(Reviews::apply(&state, updates(json!([])), &rows).is_err());
        let source =
            json!([{"title":"课程大纲","kind":"official","url":"https://www.szu.edu.cn/syllabus"}]);
        assert!(Reviews::apply(&state, updates(source), &rows).is_ok());
    }
}
