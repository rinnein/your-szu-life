//! 签到模块本地存储：课表缓存 + 按课程记忆 + 手动定位记录点。

use std::path::Path;
use super::model::{LastPoint, SavedPoint, TimetableCache};

#[derive(Debug, toasty::Model)]
pub struct TimetableCacheRecord {
    #[key]
    pub id: String,
    /// TimetableCache 整体 JSON。
    pub payload_json: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, toasty::Model)]
pub struct RollcallMemoryRecord {
    /// 课程键：LMS 用 `{course_id}`，SZU 用 `{course_name}`。
    #[key]
    pub course_key: String,
    /// LastPoint JSON；空串表示没有成功记录。
    pub last_point_json: String,
    /// 上次签到的照片（base64 JPEG）；空串表示没有。
    pub last_photo_b64: String,
    pub last_photo_mime: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, toasty::Model)]
pub struct SavedPointRecord {
    #[key]
    pub id: String,
    pub name: String,
    pub course_name: String,
    pub latitude_gcj02: f64,
    pub longitude_gcj02: f64,
    pub created_at_ms: i64,
}

#[derive(Clone)]
pub struct SigninDatabase {
    pub db: toasty::Db,
}

impl SigninDatabase {
    pub async fn open(db_path: &Path) -> Result<Self, String> {
        let db = szu_core::migrations::db::open_sqlite_db(
            db_path,
            toasty::models!(TimetableCacheRecord, RollcallMemoryRecord, SavedPointRecord),
            Some(&crate::signin::migrations::SIGNIN_MIGRATIONS),
        )
        .await?;
        Ok(Self { db })
    }

    /// 读取课表缓存；首次使用（行不存在）返回默认值，其它错误必须上抛，
    /// 避免默认数据随后被写回磁盘覆盖真实状态。
    pub async fn load_timetable(&self) -> Result<TimetableCache, String> {
        let mut db = self.db.clone();
        match TimetableCacheRecord::get_by_id(&mut db, "current").await {
            Ok(row) => serde_json::from_str(&row.payload_json)
                .map_err(|_| "签到课表缓存数据损坏".to_string()),
            Err(error) if error.is_record_not_found() => Ok(TimetableCache::default()),
            Err(error) => {
                log::warn!("读取签到课表缓存失败: {error}");
                Err("读取签到课表缓存失败".into())
            }
        }
    }

    pub async fn save_timetable(&self, cache: &TimetableCache) -> Result<(), String> {
        let payload_json =
            serde_json::to_string(cache).map_err(|_| "签到课表序列化失败".to_string())?;
        let now = chrono::Utc::now().timestamp_millis();
        let mut db = self.db.clone();
        match TimetableCacheRecord::get_by_id(&mut db, "current").await {
            Ok(mut existing) => {
                toasty::update!(existing { payload_json, updated_at_ms: now })
                    .exec(&mut db)
                    .await
                    .map_err(|e| format!("更新签到课表缓存失败: {e}"))?;
            }
            Err(error) if error.is_record_not_found() => {
                toasty::create!(TimetableCacheRecord {
                    id: "current".to_string(),
                    payload_json,
                    updated_at_ms: now,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("创建签到课表缓存失败: {e}"))?;
            }
            Err(error) => {
                return Err(format!("读取签到课表缓存失败，本次未写入: {error}"));
            }
        }
        Ok(())
    }

    /// 读取课程记忆；无记录返回默认值。
    pub async fn load_memory(&self, course_key: &str) -> Result<CourseMemory, String> {
        let mut db = self.db.clone();
        match RollcallMemoryRecord::get_by_course_key(&mut db, course_key).await {
            Ok(row) => Ok(CourseMemory {
                last_point: parse_point(&row.last_point_json),
                last_photo_b64: row.last_photo_b64,
                last_photo_mime: row.last_photo_mime,
            }),
            Err(error) if error.is_record_not_found() => Ok(CourseMemory::default()),
            Err(error) => {
                log::warn!("读取签到课程记忆失败: {error}");
                Err("读取签到课程记忆失败".into())
            }
        }
    }

    pub async fn save_last_point(
        &self,
        course_key: &str,
        point: &LastPoint,
    ) -> Result<(), String> {
        self.upsert_memory(course_key, |memory| {
            memory.last_point = Some(point.clone());
        })
        .await
    }

    pub async fn save_last_photo(
        &self,
        course_key: &str,
        photo_b64: &str,
        mime: &str,
    ) -> Result<(), String> {
        self.upsert_memory(course_key, |memory| {
            memory.last_photo_b64 = photo_b64.to_string();
            memory.last_photo_mime = mime.to_string();
        })
        .await
    }

    async fn upsert_memory(
        &self,
        course_key: &str,
        mutate: impl FnOnce(&mut CourseMemory),
    ) -> Result<(), String> {
        let mut memory = self.load_memory(course_key).await?;
        mutate(&mut memory);
        let last_point_json = memory
            .last_point
            .as_ref()
            .map(|point| serde_json::to_string(point).unwrap_or_default())
            .unwrap_or_default();
        let now = chrono::Utc::now().timestamp_millis();
        let mut db = self.db.clone();
        match RollcallMemoryRecord::get_by_course_key(&mut db, course_key).await {
            Ok(mut existing) => {
                toasty::update!(existing {
                    last_point_json,
                    last_photo_b64: memory.last_photo_b64,
                    last_photo_mime: memory.last_photo_mime,
                    updated_at_ms: now,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("更新签到课程记忆失败: {e}"))?;
            }
            Err(error) if error.is_record_not_found() => {
                toasty::create!(RollcallMemoryRecord {
                    course_key: course_key.to_string(),
                    last_point_json,
                    last_photo_b64: memory.last_photo_b64,
                    last_photo_mime: memory.last_photo_mime,
                    updated_at_ms: now,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("创建签到课程记忆失败: {e}"))?;
            }
            Err(error) => {
                return Err(format!("读取签到课程记忆失败，本次未写入: {error}"));
            }
        }
        Ok(())
    }

    pub async fn list_saved_points(&self) -> Result<Vec<SavedPoint>, String> {
        let mut db = self.db.clone();
        let rows = SavedPointRecord::all()
            .exec(&mut db)
            .await
            .map_err(|e| format!("读取已记录定位点失败: {e}"))?;
        let mut points: Vec<SavedPoint> = rows
            .into_iter()
            .map(|row| SavedPoint {
                id: row.id,
                name: row.name,
                course_name: row.course_name,
                latitude_gcj02: row.latitude_gcj02,
                longitude_gcj02: row.longitude_gcj02,
                created_at_ms: row.created_at_ms,
            })
            .collect();
        points.sort_by(|a, b| {
            b.created_at_ms
                .cmp(&a.created_at_ms)
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(points)
    }

    pub async fn get_saved_point(&self, id: &str) -> Result<Option<SavedPoint>, String> {
        let mut db = self.db.clone();
        match SavedPointRecord::get_by_id(&mut db, id).await {
            Ok(row) => Ok(Some(SavedPoint {
                id: row.id,
                name: row.name,
                course_name: row.course_name,
                latitude_gcj02: row.latitude_gcj02,
                longitude_gcj02: row.longitude_gcj02,
                created_at_ms: row.created_at_ms,
            })),
            Err(error) if error.is_record_not_found() => Ok(None),
            Err(error) => Err(format!("读取已记录定位点失败: {error}")),
        }
    }

    pub async fn save_point(
        &self,
        course_name: &str,
        latitude_gcj02: f64,
        longitude_gcj02: f64,
    ) -> Result<SavedPoint, String> {
        let existing = self.list_saved_points().await?;
        let existing_names: Vec<String> = existing.into_iter().map(|p| p.name).collect();
        let course = course_name.trim().to_string();
        let name = next_saved_point_name(&course, &existing_names);
        let id = uuid::Uuid::new_v4().to_string();
        let created_at_ms = chrono::Utc::now().timestamp_millis();
        let mut db = self.db.clone();
        toasty::create!(SavedPointRecord {
            id: id.clone(),
            name: name.clone(),
            course_name: course.clone(),
            latitude_gcj02,
            longitude_gcj02,
            created_at_ms,
        })
        .exec(&mut db)
        .await
        .map_err(|e| format!("保存定位点失败: {e}"))?;
        Ok(SavedPoint {
            id,
            name,
            course_name: course,
            latitude_gcj02,
            longitude_gcj02,
            created_at_ms,
        })
    }

    /// 删除已记录的定位点，同时清理引用该定位点的课程默认记忆（照片保留）。
    pub async fn delete_saved_point(&self, id: &str) -> Result<bool, String> {
        let mut db = self.db.clone();
        let deleted = match SavedPointRecord::get_by_id(&mut db, id).await {
            Ok(row) => {
                row.delete()
                    .exec(&mut db)
                    .await
                    .map_err(|e| format!("删除定位点失败: {e}"))?;
                true
            }
            Err(error) if error.is_record_not_found() => return Ok(false),
            Err(error) => return Err(format!("读取定位点失败: {error}")),
        };
        let memories = RollcallMemoryRecord::all()
            .exec(&mut db)
            .await
            .map_err(|e| format!("读取签到课程记忆失败: {e}"))?;
        let now = chrono::Utc::now().timestamp_millis();
        for mut row in memories {
            let matches_deleted = parse_point(&row.last_point_json)
                .and_then(|point| point.saved_point_id)
                .as_deref()
                == Some(id);
            if matches_deleted {
                toasty::update!(row {
                    last_point_json: String::new(),
                    updated_at_ms: now,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("清理引用已删除定位点的记忆失败: {e}"))?;
            }
        }
        Ok(deleted)
    }
}

pub(crate) fn next_saved_point_name(course_name: &str, existing_names: &[String]) -> String {
    let base = course_name.trim();
    let base = if base.is_empty() { "签到" } else { base };
    let prefix = format!("{base}-定位-");
    let max_seq = existing_names
        .iter()
        .filter_map(|name| name.strip_prefix(&prefix))
        .filter_map(|suffix| suffix.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    let mut seq = max_seq.saturating_add(1).max(1);
    let mut candidate = format!("{prefix}{seq}");
    while existing_names.iter().any(|name| name == &candidate) {
        seq = seq.saturating_add(1);
        candidate = format!("{prefix}{seq}");
    }
    candidate
}

fn parse_point(raw: &str) -> Option<LastPoint> {
    if raw.is_empty() {
        return None;
    }
    serde_json::from_str(raw).ok()
}

/// 单门课程的可复用签到记忆。
#[derive(Clone, Debug, Default)]
pub struct CourseMemory {
    pub last_point: Option<LastPoint>,
    pub last_photo_b64: String,
    pub last_photo_mime: String,
}

impl CourseMemory {
    pub fn has_photo(&self) -> bool {
        !self.last_photo_b64.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TempDir 必须与数据库同生命周期，否则目录被清理后写入报 readonly。
    async fn open_temp_db() -> (tempfile::TempDir, SigninDatabase) {
        let dir = tempfile::tempdir().expect("临时目录");
        let path = dir.path().join("state.sqlite");
        let db = SigninDatabase::open(&path).await.expect("打开临时数据库");
        (dir, db)
    }

    // run_sync 的多语句迁移已在迁移层验证；这里覆盖两条业务链路。

    #[tokio::test]
    async fn timetable_roundtrip() {
        let (_dir, db) = open_temp_db().await;
        assert!(db.load_timetable().await.unwrap().is_empty());
        let cache = TimetableCache {
            fetched_at_ms: 1_000,
            semester: Some("2026-2027-1".into()),
            sessions: vec![super::super::model::TimetableSession {
                date: "2026-11-13".into(),
                course_name: "概率论与数理统计".into(),
                building_name: Some("致理楼".into()),
                building_name_en: Some("Zhili Building".into()),
                classroom: Some("致理楼L1-203".into()),
                start_ms: 1_000,
                end_ms: 2_000,
                semester: None,
            }],
        };
        db.save_timetable(&cache).await.unwrap();
        let loaded = db.load_timetable().await.unwrap();
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].course_name, "概率论与数理统计");
    }

    #[tokio::test]
    async fn memory_point_and_photo_roundtrip() {
        let (_dir, db) = open_temp_db().await;
        assert!(db.load_memory("42").await.unwrap().last_point.is_none());
        let point = LastPoint {
            latitude: 22.528,
            longitude: 113.940,
            label: "致理楼".into(),
            source: "building".into(),
            saved_point_id: None,
        };
        db.save_last_point("42", &point).await.unwrap();
        db.save_last_photo("42", "aGk=", "image/jpeg").await.unwrap();
        let memory = db.load_memory("42").await.unwrap();
        assert!(memory.has_photo());
        assert_eq!(memory.last_photo_mime, "image/jpeg");
        assert_eq!(memory.last_point.unwrap().label, "致理楼");
        // 另一门课程互不影响。
        assert!(!db.load_memory("43").await.unwrap().has_photo());
    }

    #[tokio::test]
    async fn saved_points_dedup_naming_and_delete_clears_memory() {
        let (_dir, db) = open_temp_db().await;
        assert!(db.list_saved_points().await.unwrap().is_empty());

        let p1 = db.save_point("概率论与数理统计", 22.528, 113.940).await.unwrap();
        assert_eq!(p1.name, "概率论与数理统计-定位-1");
        let p2 = db.save_point("概率论与数理统计", 22.529, 113.941).await.unwrap();
        assert_eq!(p2.name, "概率论与数理统计-定位-2");
        let p_other = db.save_point("大学英语", 22.530, 113.942).await.unwrap();
        assert_eq!(p_other.name, "大学英语-定位-1");
        let p_blank = db.save_point("   ", 22.531, 113.943).await.unwrap();
        assert_eq!(p_blank.name, "签到-定位-1");

        // 课程记忆引用 p1，并存有照片。
        db.save_last_point(
            "42",
            &LastPoint {
                latitude: p1.latitude_gcj02,
                longitude: p1.longitude_gcj02,
                label: p1.name.clone(),
                source: "saved_point".into(),
                saved_point_id: Some(p1.id.clone()),
            },
        )
        .await
        .unwrap();
        db.save_last_photo("42", "aGk=", "image/jpeg").await.unwrap();

        // 删除 p1：定位点消失，引用它的 last_point 被清空，但照片保留。
        assert!(db.delete_saved_point(&p1.id).await.unwrap());
        assert!(!db.delete_saved_point(&p1.id).await.unwrap());
        assert!(db.get_saved_point(&p1.id).await.unwrap().is_none());
        let memory = db.load_memory("42").await.unwrap();
        assert!(memory.last_point.is_none());
        assert!(memory.has_photo());

        // 再为同一课程记录，序号不与现存的 2 冲突。
        let p3 = db.save_point("概率论与数理统计", 22.532, 113.944).await.unwrap();
        assert_eq!(p3.name, "概率论与数理统计-定位-3");
    }
}
