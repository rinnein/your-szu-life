use super::protocol;
use rust_xlsxwriter::Workbook;
use serde_json::Value;
use std::path::{Path, PathBuf};

const SCORES: [(&str, &str); 5] = [
    ("编程题", "coding_score"),
    ("代码补全题", "code_fill_score"),
    ("选择题", "choice_score"),
    ("填空题", "fill_in_score"),
    ("问答题", "qa_score"),
];

pub(super) fn write(directory: &Path, contest: &str, rows: &[Value]) -> Result<PathBuf, String> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_name("测验成绩").map_err(workbook_error)?;
    sheet.set_freeze_panes(1, 0).map_err(workbook_error)?;
    for (col, label) in ["学号", "姓名", "OJ 总分"]
        .into_iter()
        .chain(SCORES.map(|(label, _)| label))
        .enumerate()
    {
        sheet
            .write_string(0, col as u16, label)
            .map_err(workbook_error)?;
    }
    for (index, submission) in rows.iter().enumerate() {
        let row = index as u32 + 1;
        let user = protocol::review_user(&submission["user"]).map_err(|error| error.message)?;
        sheet
            .write_string(row, 0, &user.username)
            .map_err(workbook_error)?;
        sheet
            .write_string(row, 1, &user.name)
            .map_err(workbook_error)?;
        for (index, value) in std::iter::once(&submission["total_score"])
            .chain(SCORES.map(|(_, field)| &submission["score_per_type"][field]))
            .enumerate()
        {
            if let Some(score) = protocol::number_opt(value) {
                sheet
                    .write_number(row, index as u16 + 2, score)
                    .map_err(workbook_error)?;
            }
        }
    }

    std::fs::create_dir_all(directory).map_err(|error| format!("无法创建成绩导出目录：{error}"))?;
    let mut file = tempfile::Builder::new()
        .prefix(&format!("oj-{contest}-"))
        .suffix(".xlsx")
        .tempfile_in(directory)
        .map_err(|error| format!("无法创建成绩文件：{error}"))?;
    book.save_to_writer(file.as_file_mut())
        .map_err(workbook_error)?;
    let (_, path) = file
        .keep()
        .map_err(|error| format!("无法保留成绩文件：{error}"))?;
    Ok(path)
}

fn workbook_error(error: rust_xlsxwriter::XlsxError) -> String {
    format!("生成成绩 Excel 失败：{error}")
}
