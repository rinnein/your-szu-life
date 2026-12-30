use super::{
    client::Client,
    model::*,
    protocol::{Error, Failure, Result},
    Service,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub draft: Option<Draft>,
    pub reserve: Vec<Course>,
    pub pending: Option<Change>,
    #[serde(default)]
    pub pending_accepted: bool,
    pub day: String,
    pub operations: std::collections::HashMap<String, u8>,
    pub carry: Vec<Course>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Draft {
    pub baseline: Vec<Course>,
    pub choices: Vec<Course>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Change {
    pub course: Course,
    pub drop: bool,
}

fn name(course: &Course) -> String {
    let normalized = course
        .name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let mut name = normalized.as_str();
    for marker in [
        "(mooc)",
        "（mooc）",
        "【mooc】",
        "(线上)",
        "（线上）",
        "【线上】",
        "(慕课)",
        "（慕课）",
        "【慕课】",
    ] {
        name = name
            .trim_start_matches(marker)
            .trim_end_matches(marker)
            .trim();
    }
    name.to_owned()
}

pub fn same_course(a: &Course, b: &Course) -> bool {
    a.id == b.id
        || (!a.code.is_empty() && a.code == b.code)
        || (!name(a).is_empty() && name(a) == name(b))
}

pub(super) fn competes(a: &Course, b: &Course) -> bool {
    same_course(a, b) || (a.is_mooc && b.is_mooc) || (a.category == "TYKC" && b.category == "TYKC")
}

fn same_slot(a: &Course, b: &Course) -> bool {
    match (a.category.as_str(), b.category.as_str()) {
        ("TYKC", "TYKC") | ("XGXK", "XGXK") => true,
        ("TYKC" | "XGXK", _) | (_, "TYKC" | "XGXK") => false,
        _ => same_course(a, b),
    }
}

pub(super) fn same_test_ids(a: &Course, b: &Course) -> bool {
    let mut a_ids = a.test_ids.clone();
    let mut b_ids = b.test_ids.clone();
    a_ids.sort();
    b_ids.sort();
    a_ids == b_ids
}

fn matches(a: &Course, b: &Course) -> bool {
    a.id == b.id && a.rank == b.rank && same_test_ids(a, b)
}

fn ranked(selected: &[Course]) -> Vec<Course> {
    selected
        .iter()
        .filter(|c| c.rank.is_some())
        .cloned()
        .collect()
}

fn changes(actual: &[Course], desired: &[Course]) -> Vec<Change> {
    let mut writes: Vec<_> = actual
        .iter()
        .filter(|c| !desired.iter().any(|d| matches(c, d)))
        .map(|course| Change {
            course: course.clone(),
            drop: true,
        })
        .collect();
    let mut additions: Vec<_> = desired
        .iter()
        .filter(|c| !actual.iter().any(|a| matches(a, c)))
        .map(|course| Change {
            course: course.clone(),
            drop: false,
        })
        .collect();
    additions.sort_by_key(|change| change.course.rank);
    writes.extend(additions);
    writes
}

fn validate(choices: &[Course], confirmed: &[Course]) -> Result<()> {
    for (index, c) in choices.iter().enumerate() {
        let limit = if c.category == "XGXK" { 6 } else { 3 };
        if c.id.is_empty() || !c.rank.is_some_and(|rank| (1..=limit).contains(&rank)) {
            return Err(Error::new(Failure::Business, "志愿位置无效"));
        }
        if choices[..index]
            .iter()
            .any(|b| b.id == c.id || (b.rank == c.rank && same_slot(b, c)))
        {
            return Err(Error::new(Failure::Business, "教学班或志愿位已占用"));
        }
        if confirmed.iter().any(|b| {
            same_course(b, c)
                || (b.category == "TYKC" && c.category == "TYKC")
                || (b.is_mooc && c.is_mooc)
        }) {
            return Err(Error::new(
                Failure::Business,
                "该课程或类别已有确认的选课结果",
            ));
        }
        if c.is_mooc
            && choices[..index]
                .iter()
                .any(|b| b.is_mooc && !same_course(b, c))
        {
            return Err(Error::new(Failure::Business, "慕课限选一门"));
        }
    }
    Ok(())
}

impl Snapshot {
    pub(super) fn inherit_candidates(&mut self, selected: &[Course]) {
        if self.closed || self.plan.carry.is_empty() || self.plan.pending.is_some() {
            return;
        }
        let mut candidates = std::mem::take(&mut self.plan.carry);
        let confirmed: Vec<Course> = if self.stage == "preselect" {
            selected
                .iter()
                .filter(|c| c.rank.is_none())
                .cloned()
                .collect()
        } else {
            selected.to_vec()
        };
        candidates.retain(|c| !confirmed.iter().any(|b| competes(b, c)));
        if self.stage == "preselect" {
            let actual = ranked(selected);
            let mut desired = self
                .plan
                .draft
                .as_ref()
                .map(|d| d.choices.clone())
                .unwrap_or_else(|| actual.clone());
            for candidate in candidates {
                if candidate.rank.is_some()
                    && !desired.iter().any(|c| {
                        c.id == candidate.id
                            || (c.rank == candidate.rank && same_slot(c, &candidate))
                    })
                {
                    desired.push(candidate);
                } else if !desired.iter().any(|c| c.id == candidate.id)
                    && !self.plan.reserve.iter().any(|c| c.id == candidate.id)
                {
                    self.plan.reserve.push(candidate);
                }
            }
            if validate(&desired, &confirmed).is_ok() && !changes(&actual, &desired).is_empty() {
                self.plan.draft = Some(Draft {
                    baseline: actual,
                    choices: desired,
                });
            }
        } else if self.stage == "direct" {
            for (index, mut course) in candidates.into_iter().enumerate() {
                if self.tasks.iter().any(|t| t.course.id == course.id) {
                    continue;
                }
                course.rank = None;
                self.tasks.push(Task {
                    id: uuid::Uuid::new_v4().to_string(),
                    course,
                    old_course: None,
                    threshold: 1,
                    group: None,
                    priority: -(index as i32),
                    gear: Gear::Low,
                    failures: 0,
                    attempts: 0,
                    phase: Phase::Pending,
                    message: "上轮候选，待手动启动".into(),
                    next_at: 0,
                    started_at: None,
                    enabled: false,
                    pending: None,
                    one_shot: false,
                    goal_observed: false,
                });
            }
        } else {
            self.plan.carry = candidates;
        }
    }
}

impl Service {
    pub(super) fn require_direct(&self) -> Result<()> {
        let state = self.snapshot();
        if state.stage != "direct" || state.closed || state.plan.pending.is_some() {
            return Err(Error::new(
                Failure::Business,
                "当前未开放直选，或已有未核验操作",
            ));
        }
        Ok(())
    }

    pub(super) fn select_once(
        &self,
        client: &Client,
        mut course: Course,
        old_course: Option<Course>,
    ) -> Result<()> {
        let state = self.snapshot();
        let (ctx, info) = client.batch_info(&state.context.student)?;
        if ctx.batch != state.context.batch || stage(&info) != "direct" || !open(&info) {
            return Err(Error::new(Failure::Business, "当前未开放直选，请刷新批次"));
        }
        self.reconcile(client)?;
        self.require_direct()?;
        let state = self.snapshot();
        if state.tasks.iter().any(|t| {
            t.pending.is_some()
                || (t.old_course.is_some()
                    && matches!(
                        t.phase,
                        Phase::Dropping | Phase::Selecting | Phase::Restoring
                    ))
        }) {
            return Err(Error::new(Failure::Business, "请先核验未决选退课"));
        }
        if state.selected.iter().any(|c| c.id == course.id) {
            return Ok(());
        }
        let old = if let Some(old) = old_course {
            if !same_course(&old, &course) {
                return Err(Error::new(Failure::Business, "请选择同一课程下的教学班"));
            }
            Some(
                state
                    .selected
                    .iter()
                    .find(|c| c.id == old.id)
                    .cloned()
                    .ok_or_else(|| Error::new(Failure::Business, "原教学班已退课"))?,
            )
        } else {
            None
        };
        if state
            .selected
            .iter()
            .any(|c| competes(c, &course) && old.as_ref().is_none_or(|old| old.id != c.id))
        {
            return Err(Error::new(Failure::Business, "同课程组已有选中班级"));
        }
        if course.has_test && course.test_ids.is_empty() {
            return Err(Error::new(Failure::Business, "请先选择关联实验教学班"));
        }
        course.rank = None;
        if let Some(mut old) = old {
            if client.capacity(&state.context, &course)? <= 0 {
                return Err(Error::new(Failure::Full, "目标班已满，已保留原班"));
            }
            old.rank = None;
            if let Err(error) = self.write_once(
                client,
                &state.context,
                Change {
                    course: old.clone(),
                    drop: true,
                },
            ) {
                if self.snapshot().plan.pending.is_some() {
                    return Err(error);
                }
                let selected = client.selected(&state.context)?;
                self.record_volunteers(selected.clone())?;
                if !selected.iter().any(|course| course.id == old.id) {
                    self.write_once(
                        client,
                        &state.context,
                        Change {
                            course: old.clone(),
                            drop: false,
                        },
                    )
                    .map_err(|restore| {
                        Error::new(
                            restore.kind,
                            format!("换班失败，原班恢复失败：{}", restore.message),
                        )
                    })?;
                    return Err(Error::new(
                        error.kind,
                        format!("换班失败，已恢复原班：{}", error.message),
                    ));
                }
                return Err(error);
            }
            if let Err(error) = self.write_once(
                client,
                &state.context,
                Change {
                    course,
                    drop: false,
                },
            ) {
                if self.snapshot().plan.pending.is_some() {
                    return Err(error);
                }
                self.write_once(
                    client,
                    &state.context,
                    Change {
                        course: old,
                        drop: false,
                    },
                )
                .map_err(|restore| {
                    Error::new(
                        restore.kind,
                        format!("换班失败，原班恢复失败：{}", restore.message),
                    )
                })?;
                return Err(Error::new(
                    error.kind,
                    format!("换班失败，已恢复原班：{}", error.message),
                ));
            }
        } else {
            self.write_once(
                client,
                &state.context,
                Change {
                    course,
                    drop: false,
                },
            )?;
        }
        Ok(())
    }

    fn write_once(&self, client: &Client, ctx: &Context, change: Change) -> Result<()> {
        if self.identity()?.student_id != ctx.student {
            return Err(Error::new(Failure::Session, "账户已切换"));
        }
        {
            let mut state = self.state.lock().unwrap();
            state.plan.pending = Some(change.clone());
            state.plan.pending_accepted = false;
        }
        self.persist()?;
        self.publish();
        if let Err(e) = client.submit(ctx, &change.course, change.drop) {
            if matches!(
                e.kind,
                Failure::Business | Failure::Full | Failure::Permanent
            ) {
                let mut state = self.state.lock().unwrap();
                state.plan.pending = None;
                state.plan.pending_accepted = false;
                drop(state);
                self.persist()?;
                self.publish();
            }
            return Err(e);
        }
        self.state.lock().unwrap().plan.pending_accepted = true;
        self.persist()?;
        self.publish();
        for _ in 0..3 {
            self.reconcile(client)?;
            if self.snapshot().plan.pending.is_none() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        Err(Error::new(
            Failure::Business,
            "学校尚未确认选退结果，请刷新我的课程核验",
        ))
    }

    pub(super) fn save_draft(&self, choices: Vec<Course>, reserve: Vec<Course>) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.stage != "preselect" || s.closed {
            return Err(Error::new(Failure::Business, "当前未开放预选"));
        }
        let actual = ranked(&s.selected);
        if s.plan.pending.is_some() {
            return Err(Error::new(Failure::Business, "请先核验上次选退结果"));
        }
        // Check the class/rank identities against the current baseline when applying.
        let baseline = s
            .plan
            .draft
            .as_ref()
            .map(|d| d.baseline.clone())
            .unwrap_or(actual);
        validate(
            &choices,
            &s.selected
                .iter()
                .filter(|c| c.rank.is_none())
                .cloned()
                .collect::<Vec<_>>(),
        )?;
        let mut dedup = std::collections::HashSet::new();
        if reserve.iter().any(|c| {
            c.id.is_empty()
                || !dedup.insert(c.id.clone())
                || choices.iter().any(|selected| selected.id == c.id)
                || s.selected
                    .iter()
                    .any(|selected| selected.rank.is_none() && competes(selected, c))
        }) {
            return Err(Error::new(Failure::Business, "本地备选重复或已有选中课程"));
        }
        s.plan.draft =
            (!changes(&baseline, &choices).is_empty()).then_some(Draft { baseline, choices });
        s.plan.reserve = reserve;
        Ok(())
    }

    pub(super) fn apply_draft(&self, client: &Client) -> Result<()> {
        let initial = self.snapshot();
        let (ctx, info) = client.batch_info(&initial.context.student)?;
        if initial.stage != "preselect"
            || ctx.batch != initial.context.batch
            || stage(&info) != "preselect"
            || !open(&info)
        {
            return Err(Error::new(
                Failure::Business,
                "预选批次已关闭或变化，请刷新后查看草稿",
            ));
        }
        let selected = client.selected(&initial.context)?;
        let actual = ranked(&selected);
        if let Some(pending) = initial.plan.pending {
            self.record_volunteers(selected)?;
            if self.snapshot().plan.pending.is_some() {
                return Err(Error::new(
                    Failure::Business,
                    "上次选退结果尚未确认，请查看学校选课日志",
                ));
            }
            return Err(Error::new(
                Failure::Business,
                format!(
                    "已核验上次操作，请检查草稿后再应用：{}",
                    pending.course.name
                ),
            ));
        }
        let Some(draft) = &initial.plan.draft else {
            return Ok(());
        };
        if !changes(&draft.baseline, &actual).is_empty() {
            self.record_volunteers(selected)?;
            return Err(Error::new(
                Failure::Business,
                "学校志愿已发生变化，请核对后放弃旧草稿",
            ));
        }
        validate(
            &draft.choices,
            &selected
                .iter()
                .filter(|c| c.rank.is_none())
                .cloned()
                .collect::<Vec<_>>(),
        )?;
        let writes = changes(&actual, &draft.choices);
        if writes.iter().any(|change| {
            !change.drop && change.course.has_test && change.course.test_ids.is_empty()
        }) {
            return Err(Error::new(
                Failure::Business,
                "请先为所有待报课程选择关联实验班",
            ));
        }
        initial.plan.check_quota(&writes)?;
        for change in writes {
            if self.identity()?.student_id != initial.context.student {
                return Err(Error::new(Failure::Session, "账户已切换"));
            }
            let (ctx, info) = client.batch_info(&initial.context.student)?;
            if ctx.batch != initial.context.batch || !open(&info) || stage(&info) != "preselect" {
                return Err(Error::new(
                    Failure::Business,
                    "预选已结束，剩余更改保留为草稿",
                ));
            }
            let observed = client.selected(&initial.context)?;
            let state = self.snapshot();
            if state
                .plan
                .draft
                .as_ref()
                .is_none_or(|draft| !changes(&draft.baseline, &ranked(&observed)).is_empty())
            {
                self.record_volunteers(observed)?;
                return Err(Error::new(
                    Failure::Business,
                    "学校志愿已变化，剩余更改暂停",
                ));
            }
            if !change.drop
                && !client
                    .ranks(&initial.context, &change.course)?
                    .iter()
                    .any(|r| Some(*r) == change.course.rank)
            {
                return Err(Error::new(
                    Failure::Business,
                    format!("{} 的志愿位不可用", change.course.name),
                ));
            }
            {
                let mut state = self.state.lock().unwrap();
                let today = self::day();
                if state.plan.day != today {
                    state.plan.day = today;
                    state.plan.operations.clear();
                }
                *state
                    .plan
                    .operations
                    .entry(change.course.id.clone())
                    .or_default() += 1;
                state.plan.pending = Some(change.clone());
                state.plan.pending_accepted = false;
            }
            self.persist()?;
            self.publish();
            if let Err(e) = client.submit(&initial.context, &change.course, change.drop) {
                if matches!(
                    e.kind,
                    Failure::Business | Failure::Permanent | Failure::Full
                ) {
                    let mut state = self.state.lock().unwrap();
                    state.plan.pending = None;
                    state.plan.pending_accepted = false;
                    drop(state);
                    self.persist()?;
                    self.publish();
                }
                return Err(e);
            }
            {
                let mut state = self.state.lock().unwrap();
                state.plan.pending_accepted = true;
            }
            self.persist()?;
            self.publish();
            for _ in 0..3 {
                self.reconcile(client)?;
                if self.snapshot().plan.pending.is_none() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            if self.snapshot().plan.pending.is_some() {
                return Err(Error::new(
                    Failure::Business,
                    "学校尚未确认，未继续提交。刷新我的志愿可核验进度",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn record_volunteers(&self, selected: Vec<Course>) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        s.plan.observe(&selected);
        s.selected = selected;
        drop(s);
        self.persist()?;
        self.publish();
        Ok(())
    }
}

impl Plan {
    fn check_quota(&self, writes: &[Change]) -> Result<()> {
        let day = day();
        let mut totals = if self.day == day {
            self.operations.clone()
        } else {
            Default::default()
        };
        for change in writes {
            let count = totals.entry(change.course.id.clone()).or_default();
            if *count >= 3 {
                return Err(Error::new(
                    Failure::Business,
                    format!("{} 今日剩余操作次数不足", change.course.name),
                ));
            }
            *count += 1;
        }
        Ok(())
    }

    pub(super) fn candidates(&self, selected: &[Course]) -> Vec<Course> {
        let mut candidates = self
            .draft
            .as_ref()
            .map(|d| d.choices.clone())
            .unwrap_or_else(|| ranked(selected));
        candidates.sort_by_key(|course| course.rank);
        candidates.extend(self.reserve.clone());
        if candidates.is_empty() {
            return self.carry.clone();
        }
        candidates
    }
    pub(super) fn observe(&mut self, selected: &[Course]) {
        if let Some(change) = &self.pending {
            let reached = if change.drop {
                !selected.iter().any(|c| c.id == change.course.id)
            } else {
                selected.iter().any(|c| {
                    c.id == change.course.id
                        && (change.course.rank.is_none() || c.rank == change.course.rank)
                        && same_test_ids(c, &change.course)
                })
            };
            if reached {
                if let Some(draft) = &mut self.draft {
                    draft.baseline.retain(|c| c.id != change.course.id);
                    if !change.drop {
                        draft.baseline.push(change.course.clone());
                    }
                    if changes(&draft.baseline, &draft.choices).is_empty() {
                        self.draft = None;
                    }
                }
                self.pending = None;
                self.pending_accepted = false;
            }
        }
    }

    pub(super) fn reject_pending(&mut self) -> Option<Change> {
        if !self.pending_accepted {
            return None;
        }
        self.pending_accepted = false;
        self.pending.take()
    }
}

fn day() -> String {
    (chrono::Utc::now() + chrono::Duration::hours(8))
        .format("%Y-%m-%d")
        .to_string()
}

pub fn stage(info: &serde_json::Value) -> &'static str {
    stage_from_batch(&info["electiveBatch"])
}

pub fn stage_from_batch(batch: &serde_json::Value) -> &'static str {
    let code = super::protocol::field(batch, &["typeCode", "batchTypeCode", "electiveTypeCode"]);
    match code.as_str() {
        "01" => "preselect",
        "02" => "direct",
        _ => {
            let name = super::protocol::field(batch, &["typeName", "batchName", "name"]);
            if name.contains("预选") {
                "preselect"
            } else if ["直选", "复选", "补选"]
                .iter()
                .any(|word| name.contains(word))
            {
                "direct"
            } else {
                "unknown"
            }
        }
    }
}
pub fn open(info: &serde_json::Value) -> bool {
    super::protocol::text(&info["electiveIsOpen"]) == "1"
}

#[cfg(test)]
mod tests {
    use super::*;
    fn class(id: &str, rank: u8) -> Course {
        Course {
            id: id.into(),
            code: "TEST".into(),
            rank: Some(rank),
            ..Default::default()
        }
    }
    #[test]
    fn changes_preserve_empty_slots_and_ignore_unchanged() {
        let old = vec![class("a", 1), class("b", 2), class("c", 3)];
        let new = vec![class("b", 1), class("c", 3)];
        let writes = changes(&old, &new);
        assert_eq!(
            writes
                .iter()
                .map(|w| (w.course.id.as_str(), w.drop, w.course.rank))
                .collect::<Vec<_>>(),
            vec![
                ("a", true, Some(1)),
                ("b", true, Some(2)),
                ("b", false, Some(1))
            ]
        );
    }
    #[test]
    fn lab_section_changes_require_withdrawal_and_reapplication() {
        let mut original = class("course", 3);
        original.has_test = true;
        original.test_ids = vec!["lab-a".into()];
        let mut replacement = original.clone();
        replacement.test_ids = vec!["lab-b".into()];

        let writes = changes(&[original.clone()], &[replacement.clone()]);
        assert_eq!(writes.len(), 2);
        assert!(writes[0].drop);
        assert_eq!(writes[0].course.test_ids, vec!["lab-a"]);
        assert!(!writes[1].drop);
        assert_eq!(writes[1].course.test_ids, vec!["lab-b"]);

        let mut plan = Plan {
            pending: Some(writes[1].clone()),
            pending_accepted: true,
            ..Default::default()
        };
        plan.observe(&[original]);
        assert!(plan.pending.is_some());
        plan.observe(&[replacement]);
        assert!(plan.pending.is_none());
    }
    #[test]
    fn candidates_preserve_holes_and_queue_only_unsettled_courses() {
        let mut state = Snapshot {
            stage: "preselect".into(),
            ..Default::default()
        };
        state.plan.carry = vec![
            class("a", 1),
            class("c", 3),
            Course {
                id: "extra".into(),
                code: "B".into(),
                ..Default::default()
            },
        ];
        state.inherit_candidates(&[]);
        let choices = &state.plan.draft.as_ref().unwrap().choices;
        assert_eq!(
            choices.iter().map(|c| c.rank).collect::<Vec<_>>(),
            vec![Some(1), Some(3)]
        );
        assert_eq!(state.plan.reserve[0].id, "extra");
        let mut next = Snapshot {
            stage: "direct".into(),
            ..Default::default()
        };
        next.plan.carry = state.plan.candidates(&[]);
        next.inherit_candidates(&[class("winner", 2)]);
        assert_eq!(next.tasks.len(), 1);
        assert_eq!(next.tasks[0].course.id, "extra");
        assert!(!next.tasks[0].enabled && !next.running);
        assert!(next.tasks[0].course.rank.is_none());
    }
    #[test]
    fn fixed_slots_and_shared_elective_limit() {
        let mut a = class("a", 3);
        let mut b = class("b", 3);
        assert!(validate(&[a.clone(), b.clone()], &[]).is_err());
        a.category = "XGXK".into();
        b.category = "XGXK".into();
        b.code = "OTHER".into();
        assert!(validate(&[a.clone(), b.clone()], &[]).is_err());
        b.rank = Some(6);
        assert!(validate(&[a, b], &[]).is_ok());
    }
    #[test]
    fn quota_checks_both_steps_before_withdrawal() {
        let mut plan = Plan {
            day: day(),
            ..Default::default()
        };
        plan.operations.insert("a".into(), 2);
        let writes = changes(&[class("a", 1)], &[class("a", 3)]);
        assert!(plan.check_quota(&writes).is_err());
        assert!(plan.check_quota(&writes[..1]).is_ok());
        plan.day.clear();
        assert!(plan.check_quota(&writes).is_ok());
    }

    #[test]
    fn online_sections_and_stage_metadata() {
        let a = Course {
            name: "大学英语（MOOC）".into(),
            is_mooc: true,
            ..class("a", 1)
        };
        let b = Course {
            name: "大学英语".into(),
            code: "ENG".into(),
            ..class("b", 1)
        };
        assert!(same_course(&a, &b));
        let info = serde_json::json!({"electiveBatch":{"typeCode":"01"},"electiveIsOpen":"1"});
        assert_eq!(stage(&info), "preselect");
        assert!(open(&info));
        assert_eq!(
            stage(&serde_json::json!({"electiveBatch":{"typeCode":"02"}})),
            "direct"
        );
        assert_eq!(
            stage_from_batch(&serde_json::json!({"typeName":"第一轮预选"})),
            "preselect"
        );
        assert_eq!(
            stage_from_batch(&serde_json::json!({"typeName":"复选"})),
            "direct"
        );
    }

    #[test]
    fn confirmation_requires_exact_rank() {
        let mut plan = Plan {
            pending: Some(Change {
                course: class("a", 3),
                drop: false,
            }),
            ..Default::default()
        };
        plan.observe(&[class("a", 1)]);
        assert!(plan.pending.is_some());
        plan.observe(&[class("a", 3)]);
        assert!(plan.pending.is_none());
    }
}
