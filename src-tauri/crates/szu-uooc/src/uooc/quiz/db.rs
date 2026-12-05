use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use super::model::{Answers, Question};
use super::qa::{hash_stem, LocalBankAnswer, LocalBankQuestion, QaUploadOption, SubmittedPaperRecord};

fn row_to_bank_question(r: &BankQuestion) -> LocalBankQuestion {
    let options: Option<Vec<QaUploadOption>> =
        r.options_json.as_deref().and_then(|s| serde_json::from_str(s).ok());
    let answers: Vec<LocalBankAnswer> = serde_json::from_str(&r.answers_json).unwrap_or_default();
    let correct_answers: Vec<String> = r
        .correct_answers_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let images: Vec<super::richtext::BankImage> = r
        .images_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    LocalBankQuestion {
        cid: r.cid.clone().unwrap_or_default(),
        course_name: r.course_name.clone(),
        tid: r.tid.clone().unwrap_or_default(),
        task_name: r.task_name.clone(),
        question_id: r.question_id.clone(),
        question_type: r.question_type.clone(),
        stem: if r.stem.is_empty() { None } else { Some(r.stem.clone()) },
        options,
        blanks: r.blanks.max(0) as usize,
        answers,
        correct_answers,
        images,
        uploaded: r.uploaded,
        updated_at_ms: r.updated_at_ms,
    }
}

/// 视频时长模型 (Toasty Model)
#[derive(Debug, toasty::Model)]
pub struct VideoDuration {
    #[key]
    pub id: String, // format!("{cid}:{resource}")
    pub duration: f64,
    pub updated_at_ms: i64,
}

/// 试卷最后一次提交快照模型 (Toasty Model)
#[derive(Debug, toasty::Model)]
pub struct SubmittedPaper {
    #[key]
    pub id: String, // 复合键：format!("{cid}:{clean_tid}")
    #[index]
    pub cid: String,
    #[index]
    pub tid: String,
    pub task_title: Option<String>,
    pub questions_json: String,
    pub answers_json: String,
    pub submitted_at_ms: i64,
}

/// 题库题目模型 (Toasty Model)
#[derive(Debug, toasty::Model)]
pub struct BankQuestion {
    #[key]
    pub question_id: String,
    #[index]
    pub cid: Option<String>,
    #[index]
    pub tid: Option<String>,
    pub course_name: Option<String>,
    pub task_name: Option<String>,
    pub question_type: String,
    pub stem: String,
    #[index]
    pub stem_hash: String,
    pub options_json: Option<String>,
    /// 题目图片缓存：未上传时是 `temp_pic_id → URL`，上传成功后是 `pic_id → URL`。
    pub images_json: Option<String>,
    pub answers_json: String,
    pub correct_answers_json: Option<String>,
    pub blanks: i64,
    pub uploaded: bool,
    pub embedding_blob: Option<Vec<u8>>,
    pub updated_at_ms: i64,
}

/// 判断两组选项在「忽略图片 URL 与 HTML」的语义下是否一致。
fn options_equivalent(left: Option<&[QaUploadOption]>, right: Option<&[QaUploadOption]>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|(x, y)| {
                    x.id.eq_ignore_ascii_case(&y.id)
                        && super::qa::normalize_stem(&x.text) == super::qa::normalize_stem(&y.text)
                })
        }
        _ => false,
    }
}

/// 异步 Toasty ORM 题库数据库封装
#[derive(Clone)]
pub struct QaDatabase {
    pub db: toasty::Db,
}

impl QaDatabase {
    pub async fn open(db_path: &Path) -> Result<Self, String> {
        let db = szu_core::migrations::db::open_sqlite_db(
            db_path,
            toasty::models!(SubmittedPaper, BankQuestion, VideoDuration),
            Some(&crate::uooc::migrations::UOOC_MIGRATIONS),
        )
        .await?;
        Ok(Self { db })
    }

    /// 保存试卷最后一次提交快照（覆盖写入）
    pub async fn save_submitted_paper(&self, record: &SubmittedPaperRecord) -> Result<(), String> {
        let key = format!("{}:{}", record.cid, record.tid);
        let q_json = serde_json::to_string(&record.questions).unwrap_or_default();
        let a_json = serde_json::to_string(&record.answers).unwrap_or_default();

        let mut db = self.db.clone();
        match SubmittedPaper::get_by_id(&mut db, &key).await {
            Ok(mut existing) => {
                toasty::update!(existing {
                    cid: record.cid.clone(),
                    tid: record.tid.clone(),
                    task_title: record.task_title.clone(),
                    questions_json: q_json,
                    answers_json: a_json,
                    submitted_at_ms: record.submitted_at_ms,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("更新提交试卷记录失败: {e}"))?;
            }
            Err(error) if error.is_record_not_found() => {
                toasty::create!(SubmittedPaper {
                    id: key,
                    cid: record.cid.clone(),
                    tid: record.tid.clone(),
                    task_title: record.task_title.clone(),
                    questions_json: q_json,
                    answers_json: a_json,
                    submitted_at_ms: record.submitted_at_ms,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("创建提交试卷记录失败: {e}"))?;
            }
            Err(error) => {
                return Err(format!("读取提交试卷记录失败，本次未写入: {error}"));
            }
        }
        Ok(())
    }

    /// 查询某题单的最后一次提交快照
    pub async fn get_submitted_paper(
        &self,
        cid: Option<&str>,
        tid: &str,
    ) -> Result<Option<SubmittedPaperRecord>, String> {
        let clean_tid = super::qa::sanitize_task_id(tid);
        let mut db = self.db.clone();

        // 1. 若提供 cid，直接按复合键 id 检索
        if let Some(c) = cid {
            let key = format!("{c}:{clean_tid}");
            match SubmittedPaper::get_by_id(&mut db, &key).await {
                Ok(row) => return Ok(Some(self.row_to_submitted_paper_record(&row))),
                Err(error) if error.is_record_not_found() => {}
                Err(error) => {
                    // 读失败时不要继续走 tid 兜底：那可能返回旧试卷并覆盖当前试卷。
                    return Err(format!("读取提交试卷记录失败: {error}"));
                }
            }
        }

        // 2. 若无 cid 或精确匹配未找到，按 tid 索引检索
        let list = SubmittedPaper::filter_by_tid(clean_tid)
            .exec(&mut db)
            .await
            .map_err(|e| format!("按 tid 查询提交试卷记录失败: {e}"))?;

        let mut sorted = list.into_iter().collect::<Vec<_>>();
        sorted.sort_by(|a, b| b.submitted_at_ms.cmp(&a.submitted_at_ms));

        if let Some(row) = sorted.first() {
            return Ok(Some(self.row_to_submitted_paper_record(row)));
        }

        Ok(None)
    }

    /// 查询全部提交试卷。设备同步用：按提交时间整表交换，再由调用方做行级合并。
    pub async fn load_all_submitted_papers(&self) -> Result<Vec<SubmittedPaperRecord>, String> {
        let mut db = self.db.clone();
        let list = SubmittedPaper::all()
            .exec(&mut db)
            .await
            .map_err(|e| format!("读取全部提交试卷失败: {e}"))?;
        Ok(list
            .into_iter()
            .map(|r| self.row_to_submitted_paper_record(&r))
            .collect())
    }

    /// 查询某课程的所有提交试卷
    pub async fn load_all_submitted_papers_for_course(
        &self,
        cid: &str,
    ) -> Result<Vec<SubmittedPaperRecord>, String> {
        let mut db = self.db.clone();
        let list = SubmittedPaper::filter_by_cid(cid)
            .exec(&mut db)
            .await
            .map_err(|e| format!("按 cid 查询提交试卷列表失败: {e}"))?;

        Ok(list
            .into_iter()
            .map(|r| self.row_to_submitted_paper_record(&r))
            .collect())
    }

    fn row_to_submitted_paper_record(&self, row: &SubmittedPaper) -> SubmittedPaperRecord {
        let questions: Vec<Question> = serde_json::from_str(&row.questions_json).unwrap_or_default();
        let answers: Answers = serde_json::from_str(&row.answers_json).unwrap_or_default();
        SubmittedPaperRecord {
            cid: row.cid.clone(),
            tid: row.tid.clone(),
            task_title: row.task_title.clone(),
            questions,
            answers,
            submitted_at_ms: row.submitted_at_ms,
        }
    }

    /// 录入或更新题库单题
    pub async fn upsert_bank_question(
        &self,
        q: &LocalBankQuestion,
        cid: Option<&str>,
        tid: Option<&str>,
    ) -> Result<(), String> {
        let new_stem = q.stem.clone().unwrap_or_default();
        let new_options_json = q.options.as_ref().map(|opts| serde_json::to_string(opts).unwrap_or_default());
        let answers_json = serde_json::to_string(&q.answers).unwrap_or_default();
        let correct_answers_json = if q.correct_answers.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&q.correct_answers).unwrap_or_default())
        };
        let new_images_json = if q.images.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&q.images).unwrap_or_default())
        };

        let mut db = self.db.clone();
        match BankQuestion::get_by_question_id(&mut db, &q.question_id).await {
            Ok(mut existing) => {
                let existing_options: Option<Vec<QaUploadOption>> = existing
                    .options_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok());
                let same_content = !new_stem.is_empty()
                    && super::richtext::rich_text_equivalent(&new_stem, &existing.stem)
                    && options_equivalent(q.options.as_deref(), existing_options.as_deref());
                // 已上传且内容未变时保留服务端的正式 pic_id 引用与图片缓存，
                // 避免每次重建题库都把图片退回本地 temp_pic_id。
                let keep_uploaded_content = existing.uploaded && same_content;

                let next_stem = if new_stem.is_empty() || keep_uploaded_content {
                    existing.stem.clone()
                } else {
                    new_stem.clone()
                };
                let next_options = if keep_uploaded_content || q.options.is_none() {
                    existing.options_json.clone()
                } else {
                    new_options_json
                };
                let next_images = if keep_uploaded_content {
                    existing.images_json.clone()
                } else {
                    new_images_json
                        .clone()
                        .or_else(|| existing.images_json.clone())
                };
                let next_uploaded = if new_stem.is_empty() {
                    existing.uploaded
                } else if existing.uploaded {
                    // 内容变化后需要重新同步；内容一致则继续保持已上传状态。
                    if same_content { true } else { q.uploaded }
                } else {
                    q.uploaded
                };
                let next_cid = cid.map(str::to_string).or_else(|| existing.cid.clone());
                let next_tid = tid.map(str::to_string).or_else(|| existing.tid.clone());
                let next_cname = q.course_name.clone().or_else(|| existing.course_name.clone());
                let next_tname = q.task_name.clone().or_else(|| existing.task_name.clone());
                let next_correct =
                    correct_answers_json.or_else(|| existing.correct_answers_json.clone());
                // 重建题库时新解析经常拿不到标准答案/作答记录；这些字段必须沿用旧值，
                // 否则每次打开页面重建都会把已经积累的答案抹掉。
                let next_answers = if q.answers.is_empty() {
                    existing.answers_json.clone()
                } else {
                    answers_json
                };
                let next_stem_hash = if next_stem.is_empty() {
                    existing.stem_hash.clone()
                } else {
                    hash_stem(&next_stem)
                };
                let next_updated_at = q.updated_at_ms.max(existing.updated_at_ms);
                let embedding_blob = if keep_uploaded_content && existing.embedding_blob.is_some() {
                    existing.embedding_blob.clone()
                } else {
                    let final_options: Option<Vec<QaUploadOption>> = next_options
                        .as_deref()
                        .and_then(|s| serde_json::from_str(s).ok())
                        .or_else(|| q.options.clone());
                    let embed_text = super::qa::build_embedding_text(
                        if next_stem.is_empty() { None } else { Some(&next_stem) },
                        final_options.as_deref(),
                    );
                    Some(super::qa::vector_to_blob(
                        &super::qa::compute_local_embedding(&embed_text),
                    ))
                };

                toasty::update!(existing {
                    cid: next_cid,
                    tid: next_tid,
                    course_name: next_cname,
                    task_name: next_tname,
                    question_type: q.question_type.clone(),
                    stem: next_stem,
                    stem_hash: next_stem_hash,
                    options_json: next_options,
                    images_json: next_images,
                    answers_json: next_answers,
                    correct_answers_json: next_correct,
                    blanks: q.blanks as i64,
                    uploaded: next_uploaded,
                    embedding_blob,
                    updated_at_ms: next_updated_at,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("更新题库题目失败: {e}"))?;
            }
            Err(error) if error.is_record_not_found() => {
                let stem_hash = hash_stem(&new_stem);
                let embed_text = super::qa::build_embedding_text(
                    if new_stem.is_empty() { None } else { Some(&new_stem) },
                    q.options.as_deref(),
                );
                let embedding_blob = Some(super::qa::vector_to_blob(
                    &super::qa::compute_local_embedding(&embed_text),
                ));
                toasty::create!(BankQuestion {
                    question_id: q.question_id.clone(),
                    cid: cid.map(str::to_string),
                    tid: tid.map(str::to_string),
                    course_name: q.course_name.clone(),
                    task_name: q.task_name.clone(),
                    question_type: q.question_type.clone(),
                    stem: new_stem,
                    stem_hash,
                    options_json: new_options_json,
                    images_json: new_images_json,
                    answers_json,
                    correct_answers_json,
                    blanks: q.blanks as i64,
                    uploaded: q.uploaded,
                    embedding_blob,
                    updated_at_ms: q.updated_at_ms,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("新增题库题目失败: {e}"))?;
            }
            Err(error) => {
                return Err(format!("读取题库题目失败，本次未写入: {error}"));
            }
        }

        Ok(())
    }

    /// 上传成功后用服务端返回的正式文本覆盖本地题目。
    ///
    /// 只更新题干/选项/图片/类型与上传状态，保留本地答案、blanks 等字段；
    /// `images` 为 None 表示保留现有图片缓存（服务端响应缺少完整映射时）。
    pub async fn apply_uploaded_question(
        &self,
        tid: &str,
        question_id: &str,
        question_type: Option<&str>,
        stem: &str,
        options: Option<&[QaUploadOption]>,
        images: Option<&[super::richtext::BankImage]>,
    ) -> Result<bool, String> {
        let mut db = self.db.clone();
        match BankQuestion::get_by_question_id(&mut db, question_id).await {
            Ok(mut existing) => {
                let next_tid = existing.tid.clone().or_else(|| Some(tid.to_string()));
                let next_type = question_type
                    .map(str::to_string)
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| existing.question_type.clone());
                let options_json = options.map(|opts| serde_json::to_string(opts).unwrap_or_default());
                let next_options = options_json.or_else(|| existing.options_json.clone());
                let next_images = match images {
                    Some(images) => {
                        if images.is_empty() {
                            None
                        } else {
                            Some(serde_json::to_string(images).unwrap_or_default())
                        }
                    }
                    None => existing.images_json.clone(),
                };
                let next_stem = if stem.is_empty() {
                    existing.stem.clone()
                } else {
                    stem.to_string()
                };
                let final_options: Option<Vec<QaUploadOption>> = next_options
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok());
                let embed_text = super::qa::build_embedding_text(
                    if next_stem.is_empty() { None } else { Some(&next_stem) },
                    final_options.as_deref(),
                );
                let embedding_blob =
                    Some(super::qa::vector_to_blob(&super::qa::compute_local_embedding(&embed_text)));
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                let stem_hash = super::qa::hash_stem(&next_stem);

                toasty::update!(existing {
                    tid: next_tid,
                    question_type: next_type,
                    stem: next_stem,
                    stem_hash: stem_hash,
                    options_json: next_options,
                    images_json: next_images,
                    uploaded: true,
                    embedding_blob,
                    updated_at_ms: now,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("回写上传题目失败: {e}"))?;
                Ok(true)
            }
            Err(error) if error.is_record_not_found() => Ok(false),
            Err(error) => Err(format!("读取题库题目失败: {error}")),
        }
    }

    /// 获取题库总题数
    pub async fn count_questions(&self) -> Result<usize, String> {
        let mut db = self.db.clone();
        let all = BankQuestion::all()
            .exec(&mut db)
            .await
            .map_err(|e| format!("统计题库总数失败: {e}"))?;
        Ok(all.len())
    }

    /// 某课程本地题库中「已含答案」的题组（tid）集合。用于判断已批改题组是否还需入库。
    /// 只把含正确答案或已记录排除项的题组算作已入库：未批改时可能已写入空题组，
    /// 这类空壳不能挡住批改后的再次构建。
    pub async fn bank_tids_for_course(&self, cid: &str) -> Result<HashSet<String>, String> {
        let mut map = self.bank_tids_by_course().await?;
        Ok(map.remove(cid).unwrap_or_default())
    }

    /// 一次性读取全部课程「已含答案」的题组集合，避免逐课程重复全表扫描。
    pub async fn bank_tids_by_course(&self) -> Result<HashMap<String, HashSet<String>>, String> {
        let mut db = self.db.clone();
        let rows = BankQuestion::all()
            .exec(&mut db)
            .await
            .map_err(|e| format!("查询题库题组失败: {e}"))?;
        let mut map: HashMap<String, HashSet<String>> = HashMap::new();
        for row in rows {
            let Some(cid) = row.cid else { continue };
            let has_correct = row
                .correct_answers_json
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty() && s.trim() != "[]");
            let has_answers = !row.answers_json.trim().is_empty() && row.answers_json.trim() != "[]";
            if !(has_correct || has_answers) {
                continue;
            }
            let Some(tid) = row.tid else { continue };
            map.entry(cid)
                .or_default()
                .insert(super::qa::sanitize_task_id(&tid).to_string());
        }
        Ok(map)
    }

    /// 读取全部题库为 BTreeMap
    pub async fn load_all_bank_questions(&self) -> Result<BTreeMap<String, LocalBankQuestion>, String> {
        let mut db = self.db.clone();
        let rows = BankQuestion::all()
            .exec(&mut db)
            .await
            .map_err(|e| format!("读取全部题库题目失败: {e}"))?;

        let mut map = BTreeMap::new();
        for r in rows {
            let tid_part = r.tid.as_deref().unwrap_or_default();
            let key = super::qa::bank_key(tid_part, &r.question_id);
            map.insert(key, row_to_bank_question(&r));
        }

        Ok(map)
    }

    /// 只读取某个题组（tid）下的题库题目，避免增量同步时整库加载。
    pub async fn load_bank_questions_for_tid(
        &self,
        tid: &str,
    ) -> Result<Vec<LocalBankQuestion>, String> {
        let mut db = self.db.clone();
        let rows = BankQuestion::filter_by_tid(tid)
            .exec(&mut db)
            .await
            .map_err(|e| format!("按 tid 读取题库题目失败: {e}"))?;
        Ok(rows
            .iter()
            .filter(|r| r.tid.as_deref() == Some(tid))
            .map(row_to_bank_question)
            .collect())
    }

    /// 统计本地尚未确认上传（`uploaded == false`）且可上传的题目数量。
    ///
    /// 没有题干、没有 tid 的坏记录不计入：它们既不会被上传，也会让定时任务每轮空转。
    pub async fn count_pending_uploads(&self) -> Result<usize, String> {
        let bank = self.load_all_bank_questions().await?;
        Ok(bank
            .values()
            .filter(|q| !q.uploaded && !q.tid.trim().is_empty())
            .filter(|q| q.stem.as_deref().is_some_and(|stem| !stem.trim().is_empty()))
            .count())
    }

    /// 该题组是否已在本地题库中带有答案（正确/排除项任一），只查单个 tid。
    pub async fn bank_tid_has_answers(&self, cid: &str, tid: &str) -> Result<bool, String> {
        let questions = self.load_bank_questions_for_tid(tid).await?;
        Ok(questions
            .iter()
            .any(|q| q.cid == cid && (!q.correct_answers.is_empty() || !q.answers.is_empty())))
    }

    /// 读取全部视频时长缓存
    pub async fn load_all_video_durations(&self) -> Result<HashMap<String, f64>, String> {
        let mut db = self.db.clone();
        let rows = VideoDuration::all()
            .exec(&mut db)
            .await
            .map_err(|e| format!("读取视频时长缓存失败: {e}"))?;
        let mut map = HashMap::new();
        for r in rows {
            if r.duration.is_finite() && r.duration > 1.0 {
                map.insert(r.id, r.duration);
            }
        }
        Ok(map)
    }

    /// 保存单条视频时长
    pub async fn save_video_duration(&self, cid: &str, resource: &str, duration: f64) -> Result<(), String> {
        let key = format!("{cid}:{resource}");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let mut db = self.db.clone();
        match VideoDuration::get_by_id(&mut db, &key).await {
            Ok(mut existing) => {
                toasty::update!(existing {
                    duration,
                    updated_at_ms: now,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("更新视频时长失败: {e}"))?;
            }
            Err(error) if error.is_record_not_found() => {
                toasty::create!(VideoDuration {
                    id: key,
                    duration,
                    updated_at_ms: now,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("保存视频时长失败: {e}"))?;
            }
            Err(error) => {
                return Err(format!("读取视频时长失败，本次未写入: {error}"));
            }
        }
        Ok(())
    }

    /// 标记题目为已上传
    pub async fn mark_questions_uploaded(&self, question_ids: &[String]) -> Result<usize, String> {
        let mut count = 0;
        let mut db = self.db.clone();
        for qid in question_ids {
            match BankQuestion::get_by_question_id(&mut db, qid).await {
                Ok(mut existing) => {
                    if !existing.uploaded {
                        toasty::update!(existing { uploaded: true })
                            .exec(&mut db)
                            .await
                            .map_err(|e| format!("标记题库上传状态失败: {e}"))?;
                        count += 1;
                    }
                }
                Err(error) if error.is_record_not_found() => {}
                Err(error) => {
                    return Err(format!("读取题库题目失败: {error}"));
                }
            }
        }
        Ok(count)
    }

    /// 统计拥有特征向量的题目数量
    pub async fn count_embedding_questions(&self) -> Result<usize, String> {
        let mut db = self.db.clone();
        let rows = BankQuestion::all()
            .exec(&mut db)
            .await
            .map_err(|e| format!("查询题目失败: {e}"))?;
        Ok(rows.into_iter().filter(|r| r.embedding_blob.is_some()).count())
    }

    /// 读取所有带向量特征的题目
    pub async fn load_all_embedded_questions(&self) -> Result<Vec<(LocalBankQuestion, Vec<f32>)>, String> {
        let mut db = self.db.clone();
        let rows = BankQuestion::all()
            .exec(&mut db)
            .await
            .map_err(|e| format!("查询全部题目向量失败: {e}"))?;
        let mut res = Vec::new();
        for r in rows {
            let Some(ref blob) = r.embedding_blob else { continue };
            let vec_f32 = super::qa::blob_to_vector(blob);
            let options: Option<Vec<QaUploadOption>> = r.options_json.as_deref().and_then(|s| serde_json::from_str(s).ok());
            let answers: Vec<LocalBankAnswer> = serde_json::from_str(&r.answers_json).unwrap_or_default();
            let correct_answers: Vec<String> = r.correct_answers_json.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
            let images: Vec<super::richtext::BankImage> = r.images_json.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();

            let q_item = LocalBankQuestion {
                cid: r.cid.clone().unwrap_or_default(),
                course_name: r.course_name.clone(),
                tid: r.tid.clone().unwrap_or_default(),
                task_name: r.task_name.clone(),
                question_id: r.question_id.clone(),
                question_type: r.question_type.clone(),
                stem: if r.stem.is_empty() { None } else { Some(r.stem.clone()) },
                options,
                blanks: r.blanks.max(0) as usize,
                answers,
                correct_answers,
                images,
                uploaded: r.uploaded,
                updated_at_ms: r.updated_at_ms,
            };
            res.push((q_item, vec_f32));
        }
        Ok(res)
    }

    /// 构建内存向量检索库 (用于 AI RAG)
    pub async fn build_in_memory_rag_store(
        &self,
        cid: Option<&str>,
        tid: Option<&str>,
    ) -> Result<super::qa::InMemoryVectorStore<super::qa::QuestionRagDocument>, String> {
        let embedded = self.load_all_embedded_questions().await?;
        let mut store = super::qa::InMemoryVectorStore::default();
        let formatted = embedded
            .into_iter()
            .filter(|(q, _)| {
                if let Some(c) = cid {
                    if q.cid != c { return false; }
                }
                if let Some(t) = tid {
                    if q.tid != t { return false; }
                }
                true
            })
            .map(|(q, v_f32)| {
                let options = q.options
                    .unwrap_or_default()
                    .into_iter()
                    .map(|o| format!("{}. {}", o.id, o.text))
                    .collect();
                let doc = super::qa::QuestionRagDocument {
                    question_id: q.question_id.clone(),
                    tid: if q.tid.is_empty() { None } else { Some(q.tid) },
                    cid: if q.cid.is_empty() { None } else { Some(q.cid) },
                    stem: q.stem.unwrap_or_default(),
                    question_type: q.question_type,
                    options,
                    answers: q.correct_answers,
                };
                let embed_text = doc.to_embed_text();
                let vec_f64: Vec<f64> = v_f32.into_iter().map(|x| x as f64).collect();
                let qid = doc.question_id.clone();
                (qid, doc, vec![rig_core::embeddings::Embedding { document: embed_text, vec: vec_f64 }])
            });
        store.add_documents_with_ids(formatted);
        Ok(store)
    }

    /// 录入服务端拉取的题目与向量特征；`answers` 只包含正确答案。
    pub async fn upsert_server_question(
        &self,
        cid: Option<&str>,
        tid: &str,
        question_id: &str,
        question_type: &str,
        stem: &str,
        options: Option<&[QaUploadOption]>,
        images: &[super::richtext::BankImage],
        answers: &[String],
        embedding: &[f32],
    ) -> Result<(), String> {
        let all_answers: Vec<LocalBankAnswer> = answers
            .iter()
            .map(|value| LocalBankAnswer {
                id: None,
                values: vec![serde_json::Value::String(value.clone())],
                is_correct: true,
                source: "share".into(),
                confidence: 1.0,
            })
            .collect();
        self.upsert_server_question_with_all_answers(
            cid,
            tid,
            question_id,
            question_type,
            stem,
            options,
            images,
            &all_answers,
            embedding,
        )
        .await
    }

    /// 录入服务端拉取的题目与向量特征，保留全部答案（含错误选项）。
    pub async fn upsert_server_question_with_all_answers(
        &self,
        cid: Option<&str>,
        tid: &str,
        question_id: &str,
        question_type: &str,
        stem: &str,
        options: Option<&[QaUploadOption]>,
        images: &[super::richtext::BankImage],
        answers: &[LocalBankAnswer],
        embedding: &[f32],
    ) -> Result<(), String> {
        let stem_h = hash_stem(stem);
        let options_json = options.map(|opts| serde_json::to_string(opts).unwrap_or_default());
        let images_json = if images.is_empty() {
            None
        } else {
            Some(serde_json::to_string(images).unwrap_or_default())
        };
        let answers_json = if answers.is_empty() {
            None
        } else {
            Some(serde_json::to_string(answers).unwrap_or_default())
        };
        let correct_values: Vec<String> = answers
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
            .collect();
        let correct_answers_json = if correct_values.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&correct_values).unwrap_or_default())
        };
        let embedding_blob = super::qa::vector_to_blob(embedding);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        let mut db = self.db.clone();
        match BankQuestion::get_by_question_id(&mut db, question_id).await {
            Ok(mut existing) => {
                let next_cid = cid.map(str::to_string).or_else(|| existing.cid.clone());
                let next_tid = Some(tid.to_string()).or_else(|| existing.tid.clone());
                let next_correct =
                    correct_answers_json.or_else(|| existing.correct_answers_json.clone());
                let next_answers = answers_json.unwrap_or_else(|| existing.answers_json.clone());
                let next_options = options_json.or_else(|| existing.options_json.clone());
                let next_images = images_json.or_else(|| existing.images_json.clone());
                toasty::update!(existing {
                    cid: next_cid,
                    tid: next_tid,
                    question_type: question_type.to_string(),
                    stem: stem.to_string(),
                    stem_hash: stem_h,
                    options_json: next_options,
                    images_json: next_images,
                    correct_answers_json: next_correct,
                    answers_json: next_answers,
                    embedding_blob: Some(embedding_blob),
                    updated_at_ms: now,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("更新服务端拉取题目失败: {e}"))?;
            }
            Err(error) if error.is_record_not_found() => {
                toasty::create!(BankQuestion {
                    question_id: question_id.to_string(),
                    cid: cid.map(str::to_string),
                    tid: Some(tid.to_string()),
                    course_name: None,
                    task_name: None,
                    question_type: question_type.to_string(),
                    stem: stem.to_string(),
                    stem_hash: stem_h,
                    options_json,
                    images_json,
                    answers_json: answers_json.unwrap_or_else(|| "[]".to_string()),
                    correct_answers_json,
                    blanks: 0,
                    uploaded: true,
                    embedding_blob: Some(embedding_blob),
                    updated_at_ms: now,
                })
                .exec(&mut db)
                .await
                .map_err(|e| format!("新增服务端拉取题目失败: {e}"))?;
            }
            Err(error) => {
                return Err(format!("读取题库题目失败，本次未写入: {error}"));
            }
        }
        Ok(())
    }

    /// 清空题库所有题目
    pub async fn clear_all_questions(&self) -> Result<usize, String> {
        let mut db = self.db.clone();
        let rows = BankQuestion::all()
            .exec(&mut db)
            .await
            .map_err(|e| format!("查询全部题目失败: {e}"))?;
        let count = rows.len();
        for r in rows {
            let _ = r.delete().exec(&mut db).await;
        }
        Ok(count)
    }
}
