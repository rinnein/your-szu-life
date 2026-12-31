//! 仅影响选课大厅展示，不改变学校志愿或任务队列。
use super::{
    campus,
    catalog_reviews::{Review, ReviewUpdates, Reviews},
    ensure_batch_writable,
    model::{Campus, Course, Query, Snapshot},
    now_ms, plan,
    protocol::{Error, Failure, Result},
    Service,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    Green,
    Blue,
    Orange,
    Red,
    Purple,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    /// 查询结果中教学班的 id，不能使用课程号。
    pub id: String,
    /// 原样回传该班的课程号。
    pub code: String,
    /// 原样回传教师姓名，避免教师变化后误标。
    pub teacher: String,
    /// 可选提示颜色。
    pub color: Option<Color>,
    /// 纯文本比较依据，最多 200 字，不要包含个人联系方式。
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ranking {
    /// 查询返回的当前账户、学期、批次与校区的范围标识。
    pub scope: String,
    /// 查询返回的批次代码。
    pub batch: String,
    /// 按优先级从高到低排列，整份替换，最多 500 项，空数组清除。
    pub entries: Vec<Mark>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preferences {
    pub scope: String,
    pub muted: Vec<Course>,
    pub ranking: Option<Ranking>,
    #[serde(default)]
    pub reviews: Reviews,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            scope: uuid::Uuid::new_v4().to_string(),
            muted: vec![],
            ranking: None,
            reviews: Reviews::default(),
        }
    }
}

pub(super) fn invalid(message: &str) -> Error {
    Error::new(Failure::Business, message)
}

impl Preferences {
    pub(super) fn toggle(mut self, courses: &[Course], id: &str, muted: bool) -> Result<Self> {
        let seed = courses
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| invalid("课程列表已变化，请刷新"))?;
        let mut group = vec![seed];
        loop {
            let size = group.len();
            for c in courses {
                if !group.iter().any(|x| x.id == c.id)
                    && group.iter().any(|x| plan::same_course(x, c))
                {
                    group.push(c);
                }
            }
            if group.len() == size {
                break;
            }
        }
        self.muted
            .retain(|m| !group.iter().any(|c| plan::same_course(m, c)));
        if muted {
            for c in group {
                if !self
                    .muted
                    .iter()
                    .any(|m| m.code == c.code && m.name == c.name)
                {
                    self.muted.push(Course {
                        id: c.id.clone(),
                        code: c.code.clone(),
                        name: c.name.clone(),
                        ..Default::default()
                    });
                }
            }
        }
        Ok(self)
    }
}

pub(super) fn validate_scope(state: &Snapshot, scope: &str, batch: &str) -> Result<()> {
    ensure_batch_writable(state)?;
    if state.context.batch.is_empty()
        || scope != state.catalog_prefs.scope
        || batch != state.context.batch
    {
        return Err(invalid("选课范围已变化，请重新查询课程列表"));
    }
    Ok(())
}

fn validate(state: &Snapshot, ranking: &Ranking, courses: &[Course]) -> Result<()> {
    validate_scope(state, &ranking.scope, &ranking.batch)?;
    if ranking.entries.len() > 500 {
        return Err(invalid("教学班不能超过 500 个"));
    }
    let known: HashMap<_, _> = courses.iter().map(|c| (&c.id, c)).collect();
    let mut seen = HashSet::new();
    for entry in &ranking.entries {
        if entry.id.is_empty()
            || !seen.insert(&entry.id)
            || !known
                .get(&entry.id)
                .is_some_and(|c| c.teacher == entry.teacher && c.code == entry.code)
        {
            return Err(invalid("教学班重复、未查询或教师已变化，请重新查询"));
        }
        if entry
            .note
            .as_ref()
            .is_some_and(|n| n.chars().count() > 200 || n.chars().any(char::is_control))
        {
            return Err(invalid("注释应为不超过 200 字的单行文本"));
        }
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CatalogCourse {
    #[serde(flatten)]
    pub course: Course,
    /// 学校课程号；异号同名不是同一个评价目标。
    pub group_id: Option<String>,
    /// 与学生默认校区不同为 true；无法确认时为 null。
    pub cross_campus: Option<bool>,
    /// 课程组评价，与授课教师无关。
    pub group_review: Option<Review>,
    /// 与当前教学班、课程号及教师完全匹配的评价。
    pub class_review: Option<Review>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CatalogPage {
    /// 匿名工作区标识，随账户、学期、批次或查询校区切换。
    pub scope: String,
    /// 选课批次代码，写回建议时须原样回传。
    pub batch: String,
    /// 选课学期代码。
    pub term: String,
    /// 当前目录查询的校区代码，不代表学生默认校区或实际上课校区。
    pub campus: String,
    /// 学校档案的默认校区；缺失时不可用目录校区代替。
    pub student_campus: Option<Campus>,
    pub query: Query,
    pub courses: Vec<CatalogCourse>,
    pub complete: bool,
    pub coverage: String,
    pub updated_at: Option<i64>,
    pub total: Option<usize>,
    pub ranking: Option<Ranking>,
}

impl Service {
    pub(super) fn save_preferences(&self, prefs: Preferences) -> Result<()> {
        let mut next = self.snapshot();
        next.catalog_prefs = prefs;
        let scope =
            serde_json::to_string(&next.context).map_err(|_| invalid("无法保存选课范围"))?;
        self.cache
            .lock()
            .unwrap()
            .workspace(&next.context.student, &scope, &next)
            .map_err(Error::from)?;
        self.state.lock().unwrap().catalog_prefs = next.catalog_prefs;
        self.publish();
        Ok(())
    }

    fn advice_targets(&self, scope: &str, batch: &str) -> Result<(Snapshot, Vec<Course>)> {
        let student = self.identity()?.student_id;
        let state = self.snapshot();
        if state.context.student != student {
            return Err(invalid("选课账号已变化，请重新查询"));
        }
        validate_scope(&state, scope, batch)?;
        let (courses, _, _) = self
            .cache
            .lock()
            .unwrap()
            .catalog_rows(&student, &state.context, None)
            .map_err(Error::from)?;
        if self.identity()?.student_id != student {
            return Err(invalid("选课账号已变化，请重新查询"));
        }
        Ok((state, courses))
    }

    pub fn set_course_order(&self, ranking: Ranking) -> Result<usize> {
        let _guard = self.operation.lock().unwrap();
        let (state, courses) = self.advice_targets(&ranking.scope, &ranking.batch)?;
        validate(&state, &ranking, &courses)?;
        let mut prefs = state.catalog_prefs;
        let count = ranking.entries.len();
        prefs.ranking = (count > 0).then_some(ranking);
        self.save_preferences(prefs)?;
        Ok(count)
    }

    pub fn set_course_reviews(&self, request: ReviewUpdates) -> Result<usize> {
        let _guard = self.operation.lock().unwrap();
        let (state, courses) = self.advice_targets(&request.scope, &request.batch)?;
        let count = request.updates.len();
        let reviews = Reviews::apply(&state, request, &courses)?;
        let mut prefs = state.catalog_prefs;
        prefs.reviews = reviews;
        self.save_preferences(prefs)?;
        Ok(count)
    }

    // 不使用 Refresh，避免外部翻页顶掉用户的当前查询。
    pub fn catalog_page(&self, query: Query, cache_only: bool) -> Result<CatalogPage> {
        let _guard = self.operation.lock().unwrap();
        let student = self.identity()?.student_id;
        if query.keyword.chars().count() > 120
            || query.page > 10000
            || !["TJKC", "FANKC", "FAWKC", "XGXK", "TYKC", "FXKC", "MOOC"]
                .contains(&query.category.as_str())
        {
            return Err(invalid("课程目录、关键词或页码无效"));
        }
        let full = matches!(query.category.as_str(), "TJKC" | "FANKC" | "TYKC");
        let live_page = if cache_only {
            None
        } else {
            Some(self.read_with_peer_session(&student, |client| {
                self.check_admission(client, &student)?;
                let context = self.snapshot().context;
                let (courses, complete) = if full {
                    (client.catalog_all(&context, &query)?, true)
                } else {
                    client.catalog(&context, &query)?
                };
                Ok((context, client.mode, courses, complete))
            })?)
        };
        let s = self.snapshot();
        let (context, mode, live_page) = match live_page {
            Some((context, mode, courses, complete)) => {
                (context, mode, Some((courses, complete)))
            }
            None => (s.context.clone(), s.mode, None),
        };
        let ctx = &context;
        if ctx.batch.is_empty() {
            return Err(invalid("请先在应用中进入选课批次"));
        }
        if ctx.student != student {
            return Err(invalid("选课账号已变化，请重新查询"));
        }
        let (mut courses, complete, updated_at, total) =
            if let Some((courses, complete)) = live_page {
                let at = now_ms();
                let stored_query = if full {
                    Query {
                        category: query.category.clone(),
                        keyword: String::new(),
                        page: 0,
                    }
                } else {
                    query.clone()
                };
                let scope = serde_json::to_string(&(ctx, &stored_query))
                    .map_err(|_| invalid("查询范围无效"))?;
                let current_student = self.identity()?.student_id;
                if current_student != student
                    || !super::query_scope_current(&self.snapshot(), ctx, mode, &student)
                {
                    return Err(invalid("选课范围已变化"));
                }
                self.cache
                    .lock()
                    .unwrap()
                    .put(&student, "catalog", &scope, &(&courses, complete, at))
                    .map_err(Error::from)?;
                if full {
                    let k = query.keyword.trim().to_lowercase();
                    let all: Vec<_> = courses
                        .into_iter()
                        .filter(|c| {
                            k.is_empty()
                                || c.code.to_lowercase().contains(&k)
                                || c.name.to_lowercase().contains(&k)
                                || c.teacher.to_lowercase().contains(&k)
                        })
                        .collect();
                    let total = all.len();
                    let start = query.page as usize * 10;
                    (
                        all.into_iter().skip(start).take(10).collect(),
                        start + 10 >= total,
                        Some(at),
                        Some(total),
                    )
                } else {
                    (courses, complete, Some(at), None)
                }
            } else {
                let page = self
                    .cache
                    .lock()
                    .unwrap()
                    .catalog(&student, ctx, &query)
                    .map_err(Error::from)?;
                let cached: Vec<Course> = serde_json::from_value(page["courses"].clone())
                    .map_err(|_| invalid("无法读取课程缓存"))?;
                if full {
                    let k = query.keyword.trim().to_lowercase();
                    let all: Vec<_> = cached
                        .into_iter()
                        .filter(|c| {
                            k.is_empty()
                                || c.code.to_lowercase().contains(&k)
                                || c.name.to_lowercase().contains(&k)
                                || c.teacher.to_lowercase().contains(&k)
                        })
                        .collect();
                    let total = all.len();
                    let start = query.page as usize * 10;
                    (
                        all.into_iter().skip(start).take(10).collect(),
                        start + 10 >= total,
                        page["updatedAt"].as_i64(),
                        Some(total),
                    )
                } else {
                    (
                        cached,
                        page["complete"] == true,
                        page["updatedAt"].as_i64(),
                        page["total"].as_u64().map(|n| n as usize),
                    )
                }
            };
        if !cache_only && query.category != "TJKC" {
            self.cache
                .lock()
                .unwrap()
                .mark_recommended(ctx, &mut courses)
                .map_err(Error::from)?;
        }
        let current_student = self.identity()?.student_id;
        if current_student != student
            || !super::query_scope_current(&self.snapshot(), ctx, mode, &student)
        {
            return Err(invalid("选课范围已变化"));
        }
        let reviews = &s.catalog_prefs.reviews;
        let courses = courses
            .into_iter()
            .map(|mut course| {
                if cache_only && course.teaching_campuses.is_empty() {
                    course.teaching_campuses = campus::from_course(&course);
                }
                let group_id = (!course.code.trim().is_empty()).then(|| course.code.clone());
                CatalogCourse {
                    group_review: group_id
                        .as_ref()
                        .and_then(|id| reviews.groups.get(id))
                        .cloned(),
                    class_review: reviews.class_review(&course).cloned(),
                    cross_campus: campus::mismatch(
                        s.student_campus.as_ref(),
                        &course.teaching_campuses,
                    ),
                    group_id,
                    course,
                }
            })
            .collect();
        Ok(CatalogPage {
            scope: s.catalog_prefs.scope,
            batch: ctx.batch.clone(),
            term: ctx.term.clone(),
            campus: ctx.campus.clone(),
            student_campus: s.student_campus,
            query,
            courses,
            complete,
            coverage: if cache_only { "partial" } else { "online" }.into(),
            updated_at,
            total,
            ranking: s.catalog_prefs.ranking,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn course(id: &str, code: &str, name: &str) -> Course {
        Course {
            id: id.into(),
            code: code.into(),
            name: name.into(),
            teacher: "演示教师".into(),
            ..Default::default()
        }
    }
    #[test]
    fn rejects_stale_duplicate_or_mismatched_advice() {
        let mut s = Snapshot::default();
        s.context.batch = "first".into();
        let rows = vec![course("a", "A", "课程")];
        let mut r = Ranking {
            scope: s.catalog_prefs.scope.clone(),
            batch: "first".into(),
            entries: vec![Mark {
                id: "a".into(),
                code: "A".into(),
                teacher: "演示教师".into(),
                color: Some(Color::Blue),
                note: Some("时间合适".into()),
            }],
        };
        assert!(validate(&s, &r, &rows).is_ok());
        assert!(validate(&s, &r, &[]).is_err());
        r.entries.push(r.entries[0].clone());
        assert!(validate(&s, &r, &rows).is_err());
        r.entries.pop();
        r.entries[0].note = Some("长".repeat(201));
        assert!(validate(&s, &r, &rows).is_err());
        r.entries[0].note = None;
        r.entries[0].teacher = "变更".into();
        assert!(validate(&s, &r, &rows).is_err());
        r.entries.clear();
        r.batch = "old".into();
        assert!(validate(&s, &r, &rows).is_err());
        r.batch = "first".into();
        s.catalog_prefs = Preferences::default();
        assert!(validate(&s, &r, &rows).is_err());
    }
    #[test]
    fn old_preferences_load_without_reviews_and_catalog_rows_remain_flat() {
        let previous = serde_json::json!({"scope": "saved", "muted": [], "ranking": null});
        let prefs: Preferences = serde_json::from_value(previous).unwrap();
        assert_eq!(prefs.scope, "saved");
        assert!(prefs.reviews.groups.is_empty() && prefs.reviews.classes.is_empty());

        let row = CatalogCourse {
            course: course("a", "A", "课程"),
            group_id: Some("A".into()),
            cross_campus: None,
            group_review: None,
            class_review: None,
        };
        let json = serde_json::to_value(row).unwrap();
        assert_eq!(json["id"], "a");
        assert_eq!(json["groupId"], "A");
        assert!(json["crossCampus"].is_null());
    }

    #[test]
    fn mutes_and_restores_a_connected_group() {
        let rows = vec![
            course("1", "A", "课一"),
            course("2", "A", "课二"),
            course("3", "B", "课二"),
            course("4", "C", "课三"),
        ];
        let prefs = Preferences::default().toggle(&rows, "1", true).unwrap();
        assert_eq!(prefs.muted.len(), 3);
        assert!(prefs.toggle(&rows, "3", false).unwrap().muted.is_empty());
    }
}
