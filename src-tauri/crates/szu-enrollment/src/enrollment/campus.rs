use super::{
    model::{Campus, Course},
    protocol::field,
};
use serde_json::Value;

fn known_name(value: &str) -> Option<&'static str> {
    if value.contains("粤海") {
        Some("粤海校区")
    } else if value.contains("丽湖") || value.contains("西丽") {
        Some("丽湖校区")
    } else if value.contains("沧海") {
        Some("沧海校区")
    } else {
        None
    }
}

fn campus(code: String, name: String) -> Option<Campus> {
    let code = code.trim().to_owned();
    let name = name.trim().to_owned();
    if code.is_empty() && name.is_empty() {
        return None;
    }
    let name = if name.is_empty() {
        known_name(&code).unwrap_or_default().to_owned()
    } else {
        known_name(&name).unwrap_or(&name).to_owned()
    };
    Some(Campus { code, name })
}

pub(super) fn student_campus_from_entry(data: &Value) -> Option<Campus> {
    campus(
        field(data, &["campus", "campusCode"]),
        field(data, &["campusName", "campusDisplayName"]),
    )
}

pub(super) fn resolve_name(campus: Option<Campus>, dictionary: &Value) -> Option<Campus> {
    let mut campus = campus?;
    if !campus.name.is_empty() || campus.code.is_empty() {
        return Some(campus);
    }
    let Some(rows) = dictionary.as_array() else {
        return Some(campus);
    };
    if let Some(row) = rows
        .iter()
        .find(|row| field(row, &["code", "campusCode", "value"]) == campus.code)
    {
        campus.name = field(row, &["name", "campusName", "text"]);
        if let Some(name) = known_name(&campus.name) {
            campus.name = name.to_owned();
        }
    }
    Some(campus)
}

pub(super) fn merge_verified(current: Option<Campus>, previous: Option<Campus>) -> Option<Campus> {
    let Some(mut current) = current else {
        return previous;
    };
    let Some(previous) = previous else {
        return Some(current);
    };
    if current.name.is_empty() && current.code == previous.code {
        current.name = previous.name;
    } else if current.code.is_empty()
        && !previous.code.is_empty()
        && known_name(&current.name).is_some()
        && known_name(&current.name) == known_name(&previous.name)
    {
        current.code = previous.code;
    }
    Some(current)
}

fn same_campus(left: &Campus, right: &Campus) -> Option<bool> {
    if !left.name.is_empty() && !right.name.is_empty() {
        let left_name = known_name(&left.name).unwrap_or(left.name.as_str());
        let right_name = known_name(&right.name).unwrap_or(right.name.as_str());
        return Some(left_name == right_name);
    }
    if !left.code.is_empty() && !right.code.is_empty() {
        return Some(left.code == right.code);
    }
    None
}

/// Returns `Some(true)` if any confirmed teaching campus differs from the student's campus.
pub fn mismatch(student_campus: Option<&Campus>, teaching_campuses: &[Campus]) -> Option<bool> {
    let student_campus = student_campus?;
    if teaching_campuses.is_empty() {
        return None;
    }
    let comparisons = teaching_campuses
        .iter()
        .map(|teaching| same_campus(student_campus, teaching))
        .collect::<Vec<_>>();
    if comparisons.iter().any(|same| *same == Some(false)) {
        Some(true)
    } else if comparisons.iter().all(|same| *same == Some(true)) {
        Some(false)
    } else {
        None
    }
}

fn is_online(schedule: &str) -> bool {
    let schedule = schedule.to_lowercase();
    ["线上", "网络授课", "网课", "腾讯会议", "钉钉会议", "online"]
        .iter()
        .any(|marker| schedule.contains(marker))
}

fn schedule_campuses(schedule: &str) -> Vec<Campus> {
    let mut campuses = Vec::new();
    for segment in schedule.split(|character| matches!(character, ';' | '；' | '\n' | '\r' | '|'))
    {
        let locations = ["粤海", "丽湖", "西丽", "沧海"]
            .into_iter()
            .filter(|name| segment.contains(name))
            .filter_map(|name| campus(String::new(), name.to_owned()))
            .collect::<Vec<_>>();
        if locations.is_empty() && is_online(segment) {
            continue;
        }
        for location in locations {
            if !campuses
                .iter()
                .any(|existing| same_campus(existing, &location) == Some(true))
            {
                campuses.push(location);
            }
        }
    }
    campuses
}

pub(super) fn teaching_campuses(row: &Value, schedule: &str) -> Vec<Campus> {
    let mut campuses = Vec::new();
    if let Some(explicit) = campus(
        field(row, &["campusCode", "campus"]),
        field(
            row,
            &["campusName", "campusNameDisplay", "campusDisplayName"],
        ),
    ) {
        campuses.push(explicit);
    }
    let locations = schedule_campuses(schedule);
    if locations.len() == 1 && campuses.len() == 1 && campuses[0].name.is_empty() {
        campuses[0].name = locations[0].name.clone();
    }
    for location in locations {
        if !campuses
            .iter()
            .any(|existing| same_campus(existing, &location) == Some(true))
        {
            campuses.push(location);
        }
    }
    campuses
}

/// Extracts explicit teaching-campus data from a course's stored campus and raw schedule.
pub fn from_course(course: &Course) -> Vec<Campus> {
    let row = serde_json::json!({"campus": course.campus});
    teaching_campuses(&row, &course.schedule)
}

#[cfg(test)]
mod tests {
    use super::super::model::{Course, Snapshot};
    use super::*;
    use serde_json::json;

    #[test]
    fn student_campus_comes_only_from_student_entry_fields() {
        let entry = json!({"campus":"01", "campusName":"粤海校区"});
        assert_eq!(
            student_campus_from_entry(&entry),
            Some(Campus {
                code: "01".into(),
                name: "粤海校区".into(),
            })
        );
        assert!(student_campus_from_entry(&json!({"name":"丽湖校区"})).is_none());
    }

    #[test]
    fn missing_campus_fields_are_backward_compatible() {
        let mut course = serde_json::to_value(Course::default()).unwrap();
        course.as_object_mut().unwrap().remove("teachingCampuses");
        let course: Course = serde_json::from_value(course).unwrap();
        assert!(course.teaching_campuses.is_empty());

        let mut snapshot = serde_json::to_value(Snapshot::default()).unwrap();
        snapshot.as_object_mut().unwrap().remove("studentCampus");
        let snapshot: Snapshot = serde_json::from_value(snapshot).unwrap();
        assert!(snapshot.student_campus.is_none());
    }

    #[test]
    fn legacy_courses_can_recover_explicit_schedule_campuses() {
        let course = Course {
            campus: "01".into(),
            schedule: "2-16周 粤海校区".into(),
            ..Default::default()
        };
        assert_eq!(
            from_course(&course),
            vec![Campus {
                code: "01".into(),
                name: "粤海校区".into(),
            }]
        );
    }

    #[test]
    fn only_compares_campuses_when_identity_is_known() {
        let yuehai = Campus {
            code: "01".into(),
            name: "粤海校区".into(),
        };
        let lihu = Campus {
            code: String::new(),
            name: "丽湖校区".into(),
        };
        let yuehai_schedule = Campus {
            code: String::new(),
            name: "粤海校区".into(),
        };
        assert_eq!(mismatch(Some(&yuehai), &[lihu.clone()]), Some(true));
        assert_eq!(
            mismatch(Some(&yuehai), &[yuehai_schedule.clone()]),
            Some(false)
        );
        assert_eq!(
            mismatch(Some(&yuehai), &[yuehai_schedule.clone(), lihu.clone()]),
            Some(true)
        );
        assert_eq!(
            mismatch(
                Some(&yuehai),
                &[Campus {
                    code: "01".into(),
                    name: "丽湖校区".into(),
                }]
            ),
            Some(true)
        );
        assert_eq!(
            mismatch(
                Some(&Campus {
                    code: "01".into(),
                    name: String::new(),
                }),
                &[Campus {
                    code: String::new(),
                    name: "丽湖校区".into(),
                }]
            ),
            None
        );
        assert_eq!(
            mismatch(
                Some(&Campus {
                    code: "01".into(),
                    name: String::new(),
                }),
                &[Campus {
                    code: "02".into(),
                    name: String::new(),
                }]
            ),
            Some(true)
        );
        assert_eq!(mismatch(Some(&yuehai), &[]), None);
    }

    #[test]
    fn dictionary_enriches_only_a_matching_campus_code() {
        let campus = Some(Campus {
            code: "01".into(),
            name: String::new(),
        });
        let dictionary = json!([{"code":"01", "name":"粤海校区"}]);
        assert_eq!(
            resolve_name(campus.clone(), &dictionary).unwrap().name,
            "粤海校区"
        );
        assert!(resolve_name(campus, &json!([])).unwrap().name.is_empty());
    }
}
