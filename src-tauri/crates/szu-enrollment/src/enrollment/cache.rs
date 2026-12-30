use super::model::{Context, Course, Query};
use serde::{Serialize, de::DeserializeOwned};
use std::{cell::RefCell, collections::HashMap, path::Path};

struct Recommendations {
    context: Context,
    teachers: HashMap<String, String>,
}

#[derive(Debug, toasty::Model)]
pub struct EnrollmentSnapshot {
    #[key]
    pub id: String, // format!("{account}:{kind}:{scope}")
    #[index]
    pub account: String,
    pub kind: String,
    pub scope: String,
    pub payload: String,
    pub updated: i64,
}

pub struct Cache {
    db: toasty::Db,
    recommendations: RefCell<Option<Recommendations>>,
}

impl Cache {
    pub fn open(path: &Path) -> Result<Self, String> {
        szu_core::migrations::db::run_sync(async {
            let db = szu_core::migrations::db::open_sqlite_db(
                path,
                toasty::models!(EnrollmentSnapshot),
                Some(&crate::enrollment::migrations::ENROLLMENT_MIGRATIONS),
            )
            .await?;
            Ok(Self {
                db,
                recommendations: RefCell::new(None),
            })
        })
    }

    pub fn workspace(
        &self,
        account: &str,
        scope: &str,
        value: &impl Serialize,
    ) -> Result<(), String> {
        let raw = serde_json::to_string(value).map_err(|_| "选课缓存序列化失败")?;
        self.write(account, "workspace", &["latest", scope], &raw)
    }

    pub fn get<T: DeserializeOwned>(
        &self,
        account: &str,
        kind: &str,
        scope: &str,
    ) -> Result<Option<T>, String> {
        let key = format!("{account}:{kind}:{scope}");
        let mut db = self.db.clone();
        let raw = szu_core::migrations::db::run_sync(async {
            match EnrollmentSnapshot::get_by_id(&mut db, &key).await {
                Ok(row) => Ok(Some(row.payload)),
                Err(error) if error.is_record_not_found() => Ok(None),
                Err(error) => {
                    log::warn!("读取选课缓存失败: {error}");
                    Err("读取选课缓存失败，已保留磁盘上的原数据".to_string())
                }
            }
        })?;
        raw.map(|s| serde_json::from_str(&s).map_err(|_| "选课缓存损坏，未覆盖原数据".to_string()))
            .transpose()
    }

    // Cache 的外层互斥锁保护索引。实时刷新时避免反复解码所有历史目录。
    pub fn mark_recommended(
        &self,
        context: &Context,
        courses: &mut [Course],
    ) -> Result<(), String> {
        if courses.is_empty() {
            return Ok(());
        }
        let mut index = self.recommendations.borrow_mut();
        if index.as_ref().is_none_or(|v| v.context != *context) {
            let (rows, _, _) = self.catalog_rows(&context.student, context, Some("TJKC"))?;
            *index = Some(Recommendations {
                context: context.clone(),
                teachers: rows.into_iter().map(|c| (c.id, c.teacher)).collect(),
            });
        }
        if let Some(index) = index.as_ref() {
            for c in courses {
                c.recommended =
                    c.category == "TJKC" || index.teachers.get(&c.id) == Some(&c.teacher);
            }
        }
        Ok(())
    }

    pub fn catalog_rows(
        &self,
        account: &str,
        context: &super::model::Context,
        category: Option<&str>,
    ) -> Result<(Vec<super::model::Course>, Option<i64>, usize), String> {
        let mut db = self.db.clone();
        let rows = szu_core::migrations::db::run_sync(async {
            match EnrollmentSnapshot::filter_by_account(account)
                .exec(&mut db)
                .await
            {
                Ok(list) => {
                    let mut filtered: Vec<EnrollmentSnapshot> =
                        list.into_iter().filter(|r| r.kind == "catalog").collect();
                    filtered.sort_by(|a, b| b.updated.cmp(&a.updated));
                    Ok(filtered)
                }
                Err(e) => Err(format!("无法读取缓存目录: {e}")),
            }
        })?;

        let mut courses = Vec::<Course>::new();
        let mut seen = std::collections::HashSet::new();
        let mut updated: Option<i64> = None;
        let mut pages = 0;
        for row in rows {
            let scope = row.scope;
            let raw = row.payload;
            let Ok((stored, stored_query)) = serde_json::from_str::<(Context, Query)>(&scope)
            else {
                continue;
            };
            if &stored != context || category.is_some_and(|cat| stored_query.category != cat) {
                continue;
            }
            let (page, _, at) = serde_json::from_str::<(Vec<Course>, bool, i64)>(&raw)
                .map_err(|_| "选课缓存损坏")?;
            pages += 1;
            updated = Some(updated.unwrap_or(0).max(at));
            for mut course in page {
                course.recommended |= stored_query.category == "TJKC";
                if seen.insert(course.id.clone()) {
                    courses.push(course);
                }
            }
        }
        Ok((courses, updated, pages))
    }

    pub fn catalog(
        &self,
        account: &str,
        context: &super::model::Context,
        query: &super::model::Query,
    ) -> Result<serde_json::Value, String> {
        let full = matches!(query.category.as_str(), "TJKC" | "FANKC" | "TYKC");
        let complete_catalog = if full {
            let canonical = super::model::Query {
                category: query.category.clone(),
                keyword: String::new(),
                page: 0,
            };
            let scope = serde_json::to_string(&(context, canonical)).map_err(|e| e.to_string())?;
            self.get::<(Vec<Course>, bool, i64)>(account, "catalog", &scope)?
                .filter(|(_, complete, _)| *complete)
        } else {
            None
        };
        let (mut courses, updated, pages, stored_complete) = match complete_catalog {
            Some((courses, complete, at)) => (courses, Some(at), 1, complete),
            None => {
                let (courses, updated, pages) =
                    self.catalog_rows(account, context, Some(&query.category))?;
                let canonical = super::model::Query {
                    category: query.category.clone(),
                    keyword: String::new(),
                    page: 0,
                };
                let scope =
                    serde_json::to_string(&(context, canonical)).map_err(|e| e.to_string())?;
                let complete = self
                    .get::<(Vec<Course>, bool, i64)>(account, "catalog", &scope)?
                    .is_some_and(|(_, complete, _)| complete);
                (courses, updated, pages, complete)
            }
        };
        if query.category != "TJKC" && !courses.is_empty() {
            self.mark_recommended(context, &mut courses)?;
        }
        let keyword = query.keyword.trim().to_lowercase();
        courses.retain(|c| {
            keyword.is_empty()
                || c.code.to_lowercase().contains(&keyword)
                || c.name.to_lowercase().contains(&keyword)
                || c.teacher.to_lowercase().contains(&keyword)
        });
        courses.sort_by(|a, b| a.code.cmp(&b.code).then(a.id.cmp(&b.id)));
        let total = courses.len();
        if full {
            let coverage = if stored_complete {
                "complete"
            } else {
                "partial"
            };
            return Ok(
                serde_json::json!({"courses":courses,"total":total,"complete":stored_complete,"updatedAt":updated,"cachedPages":pages,"query":query,"coverage":coverage,"context":context}),
            );
        }
        let start = (query.page as usize).saturating_mul(10);
        let page: Vec<_> = courses.into_iter().skip(start).take(10).collect();
        Ok(
            serde_json::json!({"courses":page,"total":total,"complete":start.saturating_add(10)>=total,"updatedAt":updated,"cachedPages":pages,"query":query,"coverage":"partial","context":context}),
        )
    }

    fn write(&self, account: &str, kind: &str, scopes: &[&str], raw: &str) -> Result<(), String> {
        let now = chrono::Utc::now().timestamp_millis();
        let mut db = self.db.clone();
        szu_core::migrations::db::run_sync(async {
            let mut tx = db
                .transaction()
                .await
                .map_err(|e| format!("无法开启选课缓存事务: {e}"))?;
            for scope in scopes {
                put_in(&mut tx, account, kind, scope, raw, now).await?;
            }
            tx.commit()
                .await
                .map_err(|e| format!("无法提交选课缓存事务: {e}"))
        })
    }

    fn put_raw(&self, account: &str, kind: &str, scope: &str, raw: &str) -> Result<(), String> {
        self.write(account, kind, &[scope], raw)
    }

    pub fn put(
        &self,
        account: &str,
        kind: &str,
        scope: &str,
        value: &impl Serialize,
    ) -> Result<(), String> {
        let raw = serde_json::to_string(value).map_err(|_| "选课缓存序列化失败")?;
        self.put_raw(account, kind, scope, &raw)?;
        if kind == "catalog"
            && serde_json::from_str::<(Context, Query)>(scope)
                .is_ok_and(|(_, q)| q.category == "TJKC")
        {
            self.recommendations.take();
        }
        Ok(())
    }
}

async fn put_in(
    tx: &mut toasty::Transaction<'_>,
    account: &str,
    kind: &str,
    scope: &str,
    raw: &str,
    now: i64,
) -> Result<(), String> {
    let key = format!("{account}:{kind}:{scope}");
    match EnrollmentSnapshot::get_by_id(tx, &key).await {
        Ok(mut existing) => {
            toasty::update!(existing {
                payload: raw.to_string(),
                updated: now,
            })
            .exec(tx)
            .await
            .map_err(|e| format!("无法保存选课缓存: {e}"))?;
        }
        Err(error) if error.is_record_not_found() => {
            toasty::create!(EnrollmentSnapshot {
                id: key,
                account: account.to_string(),
                kind: kind.to_string(),
                scope: scope.to_string(),
                payload: raw.to_string(),
                updated: now,
            })
            .exec(tx)
            .await
            .map_err(|e| format!("无法保存选课缓存: {e}"))?;
        }
        Err(error) => {
            return Err(format!("读取选课缓存失败，本次未写入: {error}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use szu_core::migrations::db::run_sync;
    use toasty::stmt::Value;

    fn count_rows(db: &mut toasty::Db, account: &str) -> i64 {
        run_sync(async {
            let rows = toasty::sql::query(
                "SELECT COUNT(*) AS count FROM enrollment_snapshots WHERE account = ?1",
            )
            .bind(account.to_string())
            .exec(db)
            .await
            .unwrap();
            let Value::Record(record) = &rows[0] else {
                panic!("unexpected count row: {:?}", rows[0]);
            };
            let Value::I64(count) = record.fields[0] else {
                panic!("unexpected count value: {:?}", record.fields[0]);
            };
            count
        })
    }

    async fn fail_second_scope(
        tx: &mut toasty::Transaction<'_>,
        account: &str,
        kind: &str,
        scope: &str,
    ) -> Result<(), String> {
        let key = format!("{account}:{kind}:{scope}");
        toasty::sql::statement(
            "INSERT INTO enrollment_snapshots (id, account, kind, scope, payload, updated) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(key.clone())
        .bind(account.to_string())
        .bind(kind.to_string())
        .bind(scope.to_string())
        .bind("x".to_string())
        .bind(0_i64)
        .exec(tx)
        .await
        .map_err(|e| format!("无法保存选课缓存: {e}"))?;
        Err("模拟写入失败，整个事务应回滚".into())
    }

    #[test]
    fn workspace_writes_latest_and_scope_in_one_transaction() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(&dir.path().join("cache.sqlite")).unwrap();
        let scope = r#"{"student":"a"}"#;
        let snapshot = json!({"updated": 1});
        cache.workspace("a", scope, &snapshot).unwrap();
        assert_eq!(
            cache
                .get::<serde_json::Value>("a", "workspace", "latest")
                .unwrap(),
            Some(snapshot.clone())
        );
        assert_eq!(
            cache
                .get::<serde_json::Value>("a", "workspace", scope)
                .unwrap(),
            Some(snapshot.clone())
        );

        let updated = json!({"updated": 2});
        cache.workspace("a", scope, &updated).unwrap();
        assert_eq!(
            cache
                .get::<serde_json::Value>("a", "workspace", "latest")
                .unwrap(),
            Some(updated.clone())
        );
        assert_eq!(
            cache
                .get::<serde_json::Value>("a", "workspace", scope)
                .unwrap(),
            Some(updated)
        );
        assert_eq!(count_rows(&mut cache.db.clone(), "a"), 2);
    }

    #[test]
    fn workspace_rolls_back_all_scopes_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(&dir.path().join("cache.sqlite")).unwrap();
        let scope = r#"{"student":"a"}"#;
        cache
            .put("a", "workspace", "latest", &json!({"updated": 0}))
            .unwrap();
        assert_eq!(count_rows(&mut cache.db.clone(), "a"), 1);

        let mut db = cache.db.clone();
        let error = run_sync(async {
            let mut tx = db
                .transaction()
                .await
                .map_err(|e| format!("无法开启选课缓存事务: {e}"))?;
            put_in(&mut tx, "a", "workspace", "latest", r#"{"updated":1}"#, 1).await?;
            fail_second_scope(&mut tx, "a", "workspace", scope).await?;
            tx.commit()
                .await
                .map_err(|e| format!("无法提交选课缓存事务: {e}"))
        })
        .unwrap_err();
        assert!(error.contains("模拟写入失败"));

        assert_eq!(
            cache
                .get::<serde_json::Value>("a", "workspace", "latest")
                .unwrap(),
            Some(json!({"updated": 0}))
        );
        assert!(
            cache
                .get::<serde_json::Value>("a", "workspace", scope)
                .unwrap()
                .is_none()
        );
        assert_eq!(count_rows(&mut cache.db.clone(), "a"), 1);
    }
}
