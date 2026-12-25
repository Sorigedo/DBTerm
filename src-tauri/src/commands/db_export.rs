// db_export.rs — SQL 执行并流式写文件
//
// 流程：execute SQL → row-by-row → 按格式编码 → BufWriter → 磁盘
// 内存占用：
//   PostgreSQL — sqlx 使用 server-side cursor，真正流式，O(1) 内存
//   MySQL      — MySQL 协议在客户端缓冲结果；Rust 侧仍逐行写盘，无额外拷贝
// 取消：每 CANCEL_CHECK_INTERVAL 行检查 AtomicBool；取消后自动删除残留文件
// 编码：UTF-8 / UTF-8 BOM / GBK（使用 encoding_rs）

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as FmtWrite;
use std::io::{BufWriter, Write};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::time::Instant;
use tauri::{State, Emitter};
use crate::storage::StorageState;
use crate::commands::sqlserver::SsPool;
use crate::commands::duckdb::DuckPool;
use crate::commands::driver::DriverRegistry;
mod line_buffer;
use line_buffer::ExportLineBuffer;
mod strategies;
use strategies::ExportStrategy;

pub type ExportCancelMap = Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>;

const MAX_CACHED_TEXT_EXPORT_CHUNK_BYTES: usize = 1024 * 1024;

fn cached_text_export_sessions() -> &'static Mutex<HashMap<String, StagedExport>> {
    static SESSIONS: std::sync::OnceLock<Mutex<HashMap<String, StagedExport>>> =
        std::sync::OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

struct CachedXlsxExport {
    writer: Option<XlsxWriter>,
    rows: u64,
    staged: StagedExport,
}

fn cached_xlsx_export_sessions() -> &'static Mutex<HashMap<String, CachedXlsxExport>> {
    static SESSIONS: std::sync::OnceLock<Mutex<HashMap<String, CachedXlsxExport>>> =
        std::sync::OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn validate_cached_export_id(export_id: &str) -> Result<(), String> {
    if export_id.is_empty()
        || export_id.len() > 128
        || !export_id.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err("导出任务标识无效".into());
    }
    Ok(())
}

fn validate_cached_export_path(file_path: &str) -> Result<(), String> {
    super::db_extra::validate_path(file_path)?;
    let destination = std::path::Path::new(file_path);
    if destination.parent().is_some_and(|dir| !dir.exists()) {
        return Err("导出目录不存在".into());
    }
    Ok(())
}

/// Write into the destination directory; failure must never truncate an existing export.
pub(crate) struct StagedExport {
    pub(crate) path: String,
    destination: std::path::PathBuf,
    committed: bool,
}

impl StagedExport {
    pub(crate) fn new(destination: &str) -> Result<Self, String> {
        let destination = std::path::PathBuf::from(destination);
        let directory = destination.parent().ok_or("导出文件缺少父目录")?;
        let path = directory.join(format!("dbterm-export-{}.part", uuid::Uuid::new_v4().simple()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path)
            .map_err(|e| format!("创建临时导出文件失败: {e}"))?;
        Ok(Self { path: path.to_string_lossy().into_owned(), destination, committed: false })
    }

    pub(crate) fn commit(&mut self) -> Result<(), String> {
        std::fs::OpenOptions::new().write(true).open(&self.path)
            .and_then(|file| file.sync_all()).map_err(|e| format!("导出文件落盘失败，原文件未修改: {e}"))?;
        std::fs::rename(&self.path, &self.destination)
            .map_err(|e| format!("提交导出文件失败，原文件未主动删除: {e}"))?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for StagedExport {
    fn drop(&mut self) {
        if !self.committed { let _ = std::fs::remove_file(&self.path); }
    }
}

/// 写入前端生成的二进制导出文件（例如多结果集 Excel）。路径仍经过
/// 与流式导出相同的绝对路径/目录校验，避免任意路径写入。
#[tauri::command]
pub fn write_export_bytes(file_path: String, data: Vec<u8>) -> Result<(), String> {
    super::db_extra::validate_path(&file_path)?;
    let path = std::path::Path::new(&file_path);
    if let Some(dir) = path.parent() {
        if !dir.exists() { return Err(format!("目录不存在: {}", dir.display())); }
    }
    let mut staged = StagedExport::new(&file_path)?;
    std::fs::write(&staged.path, data).map_err(|e| format!("写入导出文件失败: {e}"))?;
    staged.commit()
}

#[tauri::command]
pub fn begin_cached_text_export(export_id: String, file_path: String) -> Result<(), String> {
    validate_cached_export_path(&file_path)?;
    validate_cached_export_id(&export_id)?;
    let mut sessions = cached_text_export_sessions()
        .lock()
        .map_err(|_| "导出写入状态不可用".to_string())?;
    if sessions.contains_key(&export_id) {
        return Err("导出任务已存在".into());
    }
    sessions.insert(export_id, StagedExport::new(&file_path)?);
    Ok(())
}

#[tauri::command]
pub fn append_cached_text_export(export_id: String, content: String) -> Result<(), String> {
    if content.len() > MAX_CACHED_TEXT_EXPORT_CHUNK_BYTES {
        return Err("导出数据块超过1MiB上限".into());
    }
    let mut sessions = cached_text_export_sessions()
        .lock()
        .map_err(|_| "导出写入状态不可用".to_string())?;
    let staged = sessions
        .get_mut(&export_id)
        .ok_or_else(|| "导出任务不存在或已结束".to_string())?;
    std::fs::OpenOptions::new()
        .append(true)
        .open(&staged.path)
        .and_then(|mut file| file.write_all(content.as_bytes()))
        .map_err(|error| format!("写入导出数据失败: {error}"))
}

#[tauri::command]
pub fn finish_cached_text_export(export_id: String) -> Result<(), String> {
    let mut staged = cached_text_export_sessions()
        .lock()
        .map_err(|_| "导出写入状态不可用".to_string())?
        .remove(&export_id)
        .ok_or_else(|| "导出任务不存在或已结束".to_string())?;
    staged.commit()
}

#[tauri::command]
pub fn abort_cached_text_export(export_id: String) -> Result<(), String> {
    cached_text_export_sessions()
        .lock()
        .map_err(|_| "导出写入状态不可用".to_string())?
        .remove(&export_id);
    Ok(())
}

#[tauri::command]
pub fn begin_cached_xlsx_export(
    export_id: String,
    file_path: String,
    columns: Vec<String>,
) -> Result<(), String> {
    begin_cached_xlsx_export_named(export_id, file_path, columns, "查询结果")
}

#[tauri::command]
pub fn begin_cached_xlsx_multi_export(
    export_id: String,
    file_path: String,
    columns: Vec<String>,
) -> Result<(), String> {
    begin_cached_xlsx_export_named(export_id, file_path, columns, "结果1")
}

fn begin_cached_xlsx_export_named(
    export_id: String,
    file_path: String,
    columns: Vec<String>,
    first_sheet_name: &str,
) -> Result<(), String> {
    validate_cached_export_path(&file_path)?;
    validate_cached_export_id(&export_id)?;
    if columns.len() > 16_384 {
        return Err("Excel 每个工作表最多 16384 列，已停止导出".into());
    }
    let mut sessions = cached_xlsx_export_sessions()
        .lock()
        .map_err(|_| "导出写入状态不可用".to_string())?;
    if sessions.contains_key(&export_id) {
        return Err("导出任务已存在".into());
    }
    let staged = StagedExport::new(&file_path)?;
    let file = std::fs::File::create(&staged.path)
        .map_err(|error| format!("创建 XLSX 临时文件失败: {error}"))?;
    let mut writer = XlsxWriter::new_with_first_sheet_name(file, first_sheet_name)?;
    writer.write_header(&columns.into_iter().map(Some).collect::<Vec<_>>())?;
    sessions.insert(
        export_id,
        CachedXlsxExport {
            writer: Some(writer),
            rows: 0,
            staged,
        },
    );
    Ok(())
}

#[tauri::command]
pub fn append_cached_xlsx_sheet(
    export_id: String,
    sheet_name: String,
    columns: Vec<String>,
) -> Result<(), String> {
    let mut sessions = cached_xlsx_export_sessions()
        .lock()
        .map_err(|_| "导出写入状态不可用".to_string())?;
    let session = sessions
        .get_mut(&export_id)
        .ok_or_else(|| "导出任务不存在或已结束".to_string())?;
    let writer = session
        .writer
        .as_mut()
        .ok_or_else(|| "XLSX 导出任务已结束".to_string())?;
    writer.start_next_sheet(
        &sheet_name,
        &columns.into_iter().map(Some).collect::<Vec<_>>(),
    )
}

#[tauri::command]
pub fn append_cached_xlsx_export(
    export_id: String,
    rows: Vec<Vec<String>>,
) -> Result<(), String> {
    let mut sessions = cached_xlsx_export_sessions()
        .lock()
        .map_err(|_| "导出写入状态不可用".to_string())?;
    let session = sessions
        .get_mut(&export_id)
        .ok_or_else(|| "导出任务不存在或已结束".to_string())?;
    let writer = session
        .writer
        .as_mut()
        .ok_or_else(|| "XLSX 导出任务已结束".to_string())?;
    for row in rows {
        writer.write_row(&row.into_iter().map(Some).collect::<Vec<_>>())?;
        session.rows += 1;
    }
    Ok(())
}

#[tauri::command]
pub fn finish_cached_xlsx_export(export_id: String) -> Result<u64, String> {
    let mut session = cached_xlsx_export_sessions()
        .lock()
        .map_err(|_| "导出写入状态不可用".to_string())?
        .remove(&export_id)
        .ok_or_else(|| "导出任务不存在或已结束".to_string())?;
    let writer = session
        .writer
        .take()
        .ok_or_else(|| "XLSX 导出任务已结束".to_string())?;
    writer.finish()?;
    session.staged.commit()?;
    std::fs::metadata(&session.staged.destination)
        .map(|metadata| metadata.len())
        .map_err(|error| format!("读取 XLSX 导出文件大小失败: {error}"))
}

#[tauri::command]
pub fn abort_cached_xlsx_export(export_id: String) -> Result<(), String> {
    cached_xlsx_export_sessions()
        .lock()
        .map_err(|_| "导出写入状态不可用".to_string())?
        .remove(&export_id);
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveEntry {
    pub name: String,
    #[serde(default)]
    pub header: String,
    pub source_path: Option<String>,
    #[serde(default)]
    pub binary: bool,
}

fn safe_archive_name(name: &str) -> Result<String, String> {
    let normalized = name.replace('\\', "/");
    if normalized.is_empty() || normalized.starts_with('/') || normalized.contains('\0')
        || normalized.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
        return Err("ZIP 条目名称无效".into());
    }
    // A drive-qualified name is rooted on Windows even though Path::is_absolute
    // on non-Windows hosts cannot recognize it. Reject it on Windows before
    // creating an archive entry.
    #[cfg(target_os = "windows")]
    if normalized.as_bytes().get(1) == Some(&b':') {
        return Err("ZIP 条目名称无效".into());
    }
    Ok(normalized)
}

#[tauri::command]
pub fn db_create_export_workspace(task_id: String) -> Result<String, String> {
    if task_id.is_empty() || !task_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("导出任务 ID 无效".into());
    }
    let dir = std::env::temp_dir().join(format!("dbterm-export-{task_id}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&dir).map_err(|e| format!("创建临时目录失败: {e}"))?;
    Ok(dir.to_string_lossy().into_owned())
}

fn validated_export_workspace(path: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|e| format!("读取临时目录失败: {e}"))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() { return Err("拒绝清理非 DBTerm 导出临时目录".into()); }
    let canonical = path.canonicalize().map_err(|e| format!("读取临时目录失败: {e}"))?;
    let temp_root = std::env::temp_dir().canonicalize().map_err(|e| format!("读取系统临时目录失败: {e}"))?;
    if canonical.parent() != Some(temp_root.as_path())
        || !canonical.file_name().and_then(|n| n.to_str()).unwrap_or("").starts_with("dbterm-export-") {
        return Err("拒绝清理非 DBTerm 导出临时目录".into());
    }
    Ok(canonical)
}

#[tauri::command]
pub fn db_cleanup_export_workspace(workspace: String) -> Result<(), String> {
    let path = std::path::PathBuf::from(workspace);
    if !path.try_exists().map_err(|e| format!("读取临时目录失败: {e}"))? { return Ok(()); }
    let canonical = validated_export_workspace(&path)?;
    std::fs::remove_dir_all(canonical).map_err(|e| format!("清理临时目录失败: {e}"))
}

#[tauri::command]
pub fn db_pack_export_archive(path: String, workspace: String, entries: Vec<ArchiveEntry>, cleanup: Option<bool>) -> Result<u64, String> {
    use std::io::{BufReader, BufWriter, Write};
    super::db_extra::validate_path(&path)?;
    let workspace_path = std::path::PathBuf::from(&workspace);
    let canonical_workspace = validated_export_workspace(&workspace_path)?;

    let result = (|| -> Result<u64, String> {
        let mut staged = StagedExport::new(&path)?;
        let file = std::fs::File::create(&staged.path).map_err(|e| format!("创建 ZIP 失败: {e}"))?;
        let mut zip = zip::ZipWriter::new(BufWriter::with_capacity(1024 * 1024, file));
        // 所有条目预先启用 ZIP64，避免未知大小的表 SQL 超过 4 GiB 后在收尾阶段失败。
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(true);
        for entry in entries {
            zip.start_file(safe_archive_name(&entry.name)?, options).map_err(|e| format!("创建 ZIP 条目失败: {e}"))?;
            if !entry.binary && !entry.header.is_empty() {
                zip.write_all(entry.header.as_bytes()).map_err(|e| format!("写入 ZIP 失败: {e}"))?;
                if !entry.header.ends_with('\n') { zip.write_all(b"\n").map_err(|e| format!("写入 ZIP 失败: {e}"))?; }
            }
            if let Some(source) = entry.source_path {
                let canonical_source = std::path::PathBuf::from(source).canonicalize().map_err(|e| format!("临时导出文件不存在: {e}"))?;
                if !canonical_source.starts_with(&canonical_workspace) { return Err("ZIP 源文件不在导出临时目录内".into()); }
                let source_file = std::fs::File::open(canonical_source).map_err(|e| format!("读取临时导出文件失败: {e}"))?;
                std::io::copy(&mut BufReader::new(source_file), &mut zip).map_err(|e| format!("写入 ZIP 数据失败: {e}"))?;
            }
        }
        let mut writer = zip.finish().map_err(|e| format!("完成 ZIP 失败: {e}"))?;
        writer.flush().map_err(|e| format!("写入 ZIP 失败: {e}"))?;
        drop(writer);
        staged.commit()?;
        Ok(std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0))
    })();
    if cleanup.unwrap_or(true) { let _ = std::fs::remove_dir_all(&canonical_workspace); }
    result
}

const PROGRESS_INTERVAL: u64 = 1_000;   // 大表持续反馈进度，避免长时间看起来卡死
const CANCEL_CHECK_INTERVAL: u64 = 500; // 每 N 行检查取消标志
const XLSX_MAX_ROWS: u64 = 1_048_576;
const TEXT_EXPORT_FLUSH_BYTES: usize = 1024 * 1024;
const XLSX_SHEET_FLUSH_BYTES: usize = 4 * 1024 * 1024;
const XLSX_XML_CHUNK_BYTES: usize = 32 * 1024;

// ── 事件 ──────────────────────────────────────────────────────────────────────

#[derive(serde::Serialize, Clone)]
pub struct ExportProgressEvt {
    pub rows: u64,
    pub elapsed_ms: u64,
    pub rows_per_sec: u64,
    pub file_bytes: u64,  // 仅最终事件非零
    pub done: bool,
    pub cancelled: bool,
    pub error: Option<String>,
    pub phase: Option<String>,
}

fn emit_export_phase(app: &tauri::AppHandle, event: &str, phase: &str) {
    let _ = app.emit(event, serde_json::json!({
        "rows": 0,
        "elapsed_ms": 0,
        "rows_per_sec": 0,
        "file_bytes": 0,
        "done": false,
        "cancelled": false,
        "error": null,
        "phase": phase,
    }));
}

// ── 连接 ──────────────────────────────────────────────────────────────────────

enum DbConn {
    // 第二个字段是 SSH 隧道守卫，需在导出期间保持存活（仅 RAII，不读取）
    MySql(sqlx::mysql::MySqlConnection, #[allow(dead_code)] Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>),
    Pg(sqlx::postgres::PgConnection, #[allow(dead_code)] Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>),
    Sqlite(sqlx::sqlite::SqliteConnection),
}

fn prepare_export_target(config: &mut crate::models::ConnConfig, selected: Option<&str>) -> Result<Option<String>, String> {
    // Same engine-aware routing as execute_query: a PG schema must never replace
    // the physical database, and a fresh SQLite connection has no attachments.
    let schema = crate::commands::query::apply_selected_query_target(config, selected)?;
    Ok(schema.map(|name| format!("\"{}\"", name.replace('"', "\"\""))))
}

fn prepare_native_export_target(config: &mut crate::models::ConnConfig, selected: Option<&str>) -> Result<Option<String>, String> {
    crate::commands::query::apply_selected_query_target(config, selected)
}

fn export_requires_readonly(config: &crate::models::ConnConfig) -> Result<bool, String> {
    let extra = match config.extra_json.as_deref() {
        Some(raw) => serde_json::from_str::<serde_json::Value>(raw).map_err(|_| "导出连接扩展配置无效")?,
        None => serde_json::json!({}),
    };
    let strategy = ExportStrategy::for_conn_type(&config.conn_type);
    Ok(config.read_only == Some(true)
        || (strategy == ExportStrategy::Sqlite && (extra.get("sqliteReadonly").and_then(|v|v.as_bool()) == Some(true)
            || extra.get("sqliteImmutable").and_then(|v|v.as_bool()) == Some(true)))
        || (strategy == ExportStrategy::Duckdb && extra.get("duckAccessMode").and_then(|v|v.as_str()) == Some("read_only")))
}

fn validate_export_readonly_sql(config: &crate::models::ConnConfig, sql: &str) -> Result<(), String> {
    if !export_requires_readonly(config)? { return Ok(()); }
    if sql.contains("/*!") || sql.contains("/*M!") {
        return Err("只读导出不接受可执行注释指令".into());
    }
    if !crate::commands::query::is_read_only_safe_stmt(sql, &config.conn_type) {
        return Err("此连接为只读模式，导出已拒绝非只读 SQL".into());
    }
    use sqlparser::{dialect::GenericDialect, tokenizer::{Token, Tokenizer}};
    let tokens=Tokenizer::new(&GenericDialect {}, sql).tokenize()
        .map_err(|_| "无法安全识别导出 SQL，只读连接已拒绝执行")?;
    let mut ended=false;
    let mut seen=false;
    for token in tokens {
        if matches!(token,Token::Whitespace(_)) { continue; }
        if token == Token::SemiColon { ended=true; continue; }
        if ended { return Err("只读导出仅接受单条查询，已拒绝多语句脚本".into()); }
        seen=true;
        if let Token::Word(word)=token {
            if word.quote_style.is_none() && ["INSERT","UPDATE","DELETE","MERGE","DROP","CREATE","ALTER","TRUNCATE","GRANT","REVOKE","REPLACE","CALL","EXEC","EXECUTE","INTO","ATTACH","DETACH","VACUUM","PRAGMA","SET","COPY","INSTALL","LOAD"].contains(&word.value.to_ascii_uppercase().as_str()) {
                return Err("只读导出 SQL 包含写入或会话修改指令，已拒绝执行".into());
            }
        }
    }
    if !seen { return Err("导出 SQL 为空".into()); }
    Ok(())
}

// ── 格式写入 ──────────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
struct IdentQuote {
    quote_identifier: fn(&str) -> String,
    folds_ascii_case: bool,
}

impl IdentQuote {
    fn new(quote_identifier: fn(&str) -> String, folds_ascii_case: bool) -> Self {
        Self { quote_identifier, folds_ascii_case }
    }

    fn quote(&self, identifier: &str) -> String {
        (self.quote_identifier)(identifier)
    }

    fn folds_ascii_case(&self) -> bool {
        self.folds_ascii_case
    }
}

enum RowWriter<'a> {
    Csv { sep: u8 },                     // CSV or TSV
    Jsonl,
    Json { wrote_any: bool },
    Md,
    Sql { table: &'a str, quote: IdentQuote },
}

impl<'a> RowWriter<'a> {
    fn validate_columns(&self, cols: &[String]) -> Result<(),String> {
        if matches!(self,Self::Jsonl|Self::Json {..}|Self::Sql {..}) {
            let fold=matches!(self,Self::Sql {quote,..} if quote.folds_ascii_case());
            let mut seen=std::collections::HashSet::new();
            for column in cols {
                let key=if fold {column.to_ascii_lowercase()} else {column.clone()};
                if !seen.insert(key) {
                    return Err(format!("结果包含重复列名 {}，此格式无法无损表示；请为每列设置唯一别名，已停止导出",column));
                }
            }
        }
        Ok(())
    }

    fn write_header_to(&mut self, out: &mut String, cols: &[String]) -> Result<(),String> {
        self.validate_columns(cols)?;
        match self {
            Self::Csv { sep } => {
                push_delimited_line(out, *sep, cols.iter().map(|c| Some(c.as_str())));
            }
            Self::Md => {
                out.push('|');
                for col in cols {
                    out.push(' ');
                    push_md_cell(out, col);
                    out.push_str(" |");
                }
                out.push('\n');
                out.push('|');
                for col in cols {
                    out.push(' ');
                    out.push_str(&"-".repeat(col.chars().count().max(3)));
                    out.push_str(" |");
                }
                out.push('\n');
            }
            Self::Json { .. } => out.push_str("[\n"),
            Self::Sql { .. } | Self::Jsonl => {}
        }
        Ok(())
    }

    fn write_row_to(&mut self, out: &mut String, cols: &[String], vals: &[Option<String>]) -> Result<(),String> {
        self.validate_columns(cols)?;
        if cols.len()!=vals.len() { return Err("导出行与字段数量不一致，已停止导出".into()); }
        match self {
            Self::Csv { sep } => {
                push_delimited_line(out, *sep, vals.iter().map(|v| v.as_deref()));
            }
            Self::Jsonl => {
                let mut obj = serde_json::Map::new();
                for (c, v) in cols.iter().zip(vals.iter()) {
                    obj.insert(c.clone(), match v {
                        None    => serde_json::Value::Null,
                        Some(s) => serde_json::Value::String(s.clone()),
                    });
                }
                let mut line = serde_json::to_string(&obj).unwrap_or_default();
                line.push('\n');
                out.push_str(&line);
            }
            Self::Json { wrote_any } => {
                if *wrote_any {
                    out.push_str(",\n");
                }
                let mut obj = serde_json::Map::new();
                for (c, v) in cols.iter().zip(vals.iter()) {
                    obj.insert(c.clone(), match v {
                        None    => serde_json::Value::Null,
                        Some(s) => serde_json::Value::String(s.clone()),
                    });
                }
                out.push_str(&serde_json::to_string(&obj).unwrap_or_default());
                *wrote_any = true;
            }
            Self::Md => {
                out.push('|');
                for val in vals {
                    out.push(' ');
                    push_md_cell(out, val.as_deref().unwrap_or("NULL"));
                    out.push_str(" |");
                }
                out.push('\n');
            }
            Self::Sql { .. } => return Err("SQL 导出需要数据库专属值编码".into()),
        }
        Ok(())
    }

    fn write_finish_to(&mut self, out: &mut String) {
        if matches!(self, Self::Json { .. }) {
            out.push_str("\n]\n");
        }
    }
}

fn push_delimited_line<'a>(out: &mut String, sep: u8, cells: impl Iterator<Item = Option<&'a str>>) {
    let mut first = true;
    for cell in cells {
        if !first { out.push(sep as char); }
        first = false;
        if let Some(s) = cell {
            if sep == b',' {
                push_csv_cell(out, s);
            } else {
                push_tsv_cell(out, s);
            }
        }
    }
    out.push('\n');
}

fn push_csv_cell(out: &mut String, s: &str) {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        out.push('"');
        for ch in s.chars() {
            if ch == '"' {
                out.push_str("\"\"");
            } else {
                out.push(ch);
            }
        }
        out.push('"');
    } else {
        out.push_str(s);
    }
}

fn push_tsv_cell(out: &mut String, s: &str) {
    // Use the same quoted-field convention as the CSV/TSV importer.
    // Replacing embedded separators or line breaks with spaces changes data.
    if s.contains('\t') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        out.push('"');
        for ch in s.chars() {
            if ch == '"' { out.push('"'); }
            out.push(ch);
        }
        out.push('"');
    } else { out.push_str(s); }
}

fn push_md_cell(out: &mut String, s: &str) {
    for ch in s.chars() {
        if ch == '|' {
            out.push_str("\\|");
        } else if ch == '\n' || ch == '\r' {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
}

// ── XLSX 流式写入 ────────────────────────────────────────────────────────────

struct XlsxWriter {
    zip: zip::ZipWriter<BufWriter<std::fs::File>>,
    row: u64,
    sheet: u32,
    max_rows_per_sheet: u64,
    sheet_names: Vec<String>,
    header: Option<Vec<Option<String>>>,
    col_refs: Vec<String>,
    xml_chunk_buf: String,
    sheet_buf: String,
    #[cfg(test)]
    max_sheet_buf_len: usize,
}

enum XlsxCell<'a> {
    Text(Cow<'a, str>),
    Number(Cow<'a, str>),
}

impl XlsxWriter {
    fn new(file: std::fs::File) -> Result<Self, String> {
        Self::new_with_row_limit(file, XLSX_MAX_ROWS)
    }

    #[cfg(test)]
    fn new_with_row_limit_for_test(file: std::fs::File, max_rows_per_sheet: u64) -> Result<Self, String> {
        Self::new_with_row_limit(file, max_rows_per_sheet)
    }

    fn new_with_row_limit(file: std::fs::File, max_rows_per_sheet: u64) -> Result<Self, String> {
        Self::new_with_row_limit_and_first_sheet(file, max_rows_per_sheet, None)
    }

    fn new_with_first_sheet_name(file: std::fs::File, name: &str) -> Result<Self, String> {
        Self::new_with_row_limit_and_first_sheet(file, XLSX_MAX_ROWS, Some(name.to_string()))
    }

    fn new_with_row_limit_and_first_sheet(
        file: std::fs::File,
        max_rows_per_sheet: u64,
        first_sheet_name: Option<String>,
    ) -> Result<Self, String> {
        if max_rows_per_sheet < 2 {
            return Err("Excel 每个工作表至少需要 2 行容量（表头 + 数据）".into());
        }
        let mut zip = zip::ZipWriter::new(BufWriter::with_capacity(1024 * 1024, file));

        Self::start_sheet_file(&mut zip, 1)?;
        Ok(Self {
            zip,
            row: 0,
            sheet: 1,
            max_rows_per_sheet,
            sheet_names: vec![first_sheet_name.unwrap_or_else(|| "查询结果1".into())],
            header: None,
            col_refs: Vec::new(),
            xml_chunk_buf: String::with_capacity(XLSX_XML_CHUNK_BYTES + 8),
            sheet_buf: String::with_capacity(XLSX_SHEET_FLUSH_BYTES + 64 * 1024),
            #[cfg(test)]
            max_sheet_buf_len: 0,
        })
    }

    fn start_sheet_file(
        zip: &mut zip::ZipWriter<BufWriter<std::fs::File>>,
        sheet: u32,
    ) -> Result<(), String> {
        let options = xlsx_sheet_options();
        zip.start_file(format!("xl/worksheets/sheet{sheet}.xml"), options)
            .map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#)
            .map_err(|e| format!("写入 XLSX 失败: {e}"))
    }

    fn close_sheet(&mut self) -> Result<(), String> {
        self.flush_sheet_buf()?;
        self.zip.write_all(b"</sheetData></worksheet>").map_err(|e| format!("写入 XLSX 失败: {e}"))
    }

    fn write_header(&mut self, vals: &[Option<String>]) -> Result<(), String> {
        if vals.len()>16384 {return Err("Excel 每个工作表最多 16384 列，已停止导出".into());}
        self.header = Some(vals.to_vec());
        self.col_refs = (0..vals.len()).map(xlsx_col_ref).collect();
        self.write_row_raw(vals)
    }

    fn rollover_sheet(&mut self) -> Result<(), String> {
        let name = format!("查询结果{}", self.sheet + 1);
        let header = self.header.clone().ok_or("XLSX 工作表缺少表头")?;
        self.start_next_sheet(&name, &header)
    }

    fn start_next_sheet(&mut self, name: &str, header: &[Option<String>]) -> Result<(), String> {
        validate_xlsx_sheet_name(name)?;
        if self.sheet_names.iter().any(|existing| existing.eq_ignore_ascii_case(name)) {
            return Err(format!("XLSX 工作表名称重复: {name}"));
        }
        if header.len() > 16_384 {
            return Err("Excel 每个工作表最多 16384 列，已停止导出".into());
        }
        self.close_sheet()?;
        self.sheet += 1;
        self.row = 0;
        self.header = None;
        self.sheet_names.push(name.to_string());
        Self::start_sheet_file(&mut self.zip, self.sheet)?;
        self.write_header(header)
    }

    fn write_row(&mut self, vals: &[Option<String>]) -> Result<(), String> {
        if self.row >= self.max_rows_per_sheet {
            self.rollover_sheet()?;
        }
        self.write_cells_raw(
            &vals
                .iter()
                .map(|value| value.as_deref().map(|text| XlsxCell::Text(Cow::Borrowed(text))))
                .collect::<Vec<_>>(),
        )
    }

    fn write_row_cells(&mut self, vals: &[Option<XlsxCell<'_>>]) -> Result<(), String> {
        if self.row >= self.max_rows_per_sheet {
            self.rollover_sheet()?;
        }
        self.write_cells_raw(vals)
    }

    fn write_row_raw(&mut self, vals: &[Option<String>]) -> Result<(), String> {
        self.write_cells_raw(
            &vals
                .iter()
                .map(|value| value.as_deref().map(|text| XlsxCell::Text(Cow::Borrowed(text))))
                .collect::<Vec<_>>(),
        )
    }

    fn write_cells_raw(&mut self, vals: &[Option<XlsxCell<'_>>]) -> Result<(), String> {
        if vals.len()>16384 || self.header.as_ref().is_some_and(|header|header.len()!=vals.len()) {
            return Err("Excel 导出行与表头列数不一致或超过列数上限，已停止导出".into());
        }
        self.row += 1;
        let row_number = self.row;
        self.sheet_buf
            .write_fmt(format_args!(r#"<row r="{}">"#, row_number))
            .map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        self.flush_sheet_if_full()?;
        for (idx, val) in vals.iter().enumerate() {
            if let Some(cell_value) = val {
                let col_ref = self.col_refs.get(idx).map(String::as_str).unwrap_or("");
                match cell_value {
                    XlsxCell::Text(s) => {
                        self.sheet_buf
                            .write_fmt(format_args!(r#"<c r="{col_ref}{row_number}" t="inlineStr"><is><t xml:space="preserve">"#))
                            .map_err(|e| format!("写入 XLSX 失败: {e}"))?;
                        self.flush_sheet_if_full()?;
                        self.append_xml_text_bounded(s)?;
                        self.append_sheet_chunk("</t></is></c>")?;
                    }
                    XlsxCell::Number(s) => {
                        self.sheet_buf
                            .write_fmt(format_args!(r#"<c r="{col_ref}{row_number}"><v>"#))
                            .map_err(|e| format!("写入 XLSX 失败: {e}"))?;
                        self.flush_sheet_if_full()?;
                        self.append_raw_text_bounded(s)?;
                        self.append_sheet_chunk("</v></c>")?;
                    }
                }
            }
        }
        self.append_sheet_chunk("</row>")?;
        Ok(())
    }

    fn append_sheet_chunk(&mut self, chunk: &str) -> Result<(), String> {
        self.sheet_buf.push_str(chunk);
        self.flush_sheet_if_full()
    }

    fn flush_sheet_if_full(&mut self) -> Result<(), String> {
        #[cfg(test)]
        {
            self.max_sheet_buf_len = self.max_sheet_buf_len.max(self.sheet_buf.len());
        }
        if self.sheet_buf.len() >= XLSX_SHEET_FLUSH_BYTES {
            self.flush_sheet_buf()?;
        }
        Ok(())
    }

    fn append_xml_text_bounded(&mut self, text: &str) -> Result<(), String> {
        if !text
            .bytes()
            .any(|byte| matches!(byte, b'&' | b'<' | b'>' | b'"' | b'\'' | b'_' | 0..=31))
            && !text.contains('\u{FFFE}')
            && !text.contains('\u{FFFF}')
        {
            return self.append_raw_text_bounded(text);
        }
        self.xml_chunk_buf.clear();
        for (index, ch) in text.char_indices() {
            if ch == '_' {
                let tail = &text.as_bytes()[index..];
                if tail.len() >= 7
                    && tail[1] == b'x'
                    && tail[2..6].iter().all(u8::is_ascii_hexdigit)
                    && tail[6] == b'_'
                {
                    self.xml_chunk_buf.push_str("_x005F_");
                } else {
                    self.xml_chunk_buf.push(ch);
                }
            } else {
                match ch {
                    '&' => self.xml_chunk_buf.push_str("&amp;"),
                    '<' => self.xml_chunk_buf.push_str("&lt;"),
                    '>' => self.xml_chunk_buf.push_str("&gt;"),
                    '"' => self.xml_chunk_buf.push_str("&quot;"),
                    '\'' => self.xml_chunk_buf.push_str("&apos;"),
                    '\u{0}'..='\u{8}' | '\u{B}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' => {
                        write!(self.xml_chunk_buf, "_x{:04X}_", ch as u32)
                            .expect("String write cannot fail");
                    }
                    _ => self.xml_chunk_buf.push(ch),
                }
            }
            if self.xml_chunk_buf.len() >= XLSX_XML_CHUNK_BYTES {
                let mut chunk = std::mem::take(&mut self.xml_chunk_buf);
                self.append_sheet_chunk(&chunk)?;
                chunk.clear();
                self.xml_chunk_buf = chunk;
            }
        }
        if !self.xml_chunk_buf.is_empty() {
            let mut chunk = std::mem::take(&mut self.xml_chunk_buf);
            self.append_sheet_chunk(&chunk)?;
            chunk.clear();
            self.xml_chunk_buf = chunk;
        }
        Ok(())
    }

    fn append_raw_text_bounded(&mut self, text: &str) -> Result<(), String> {
        let mut start = 0;
        while start < text.len() {
            let mut end = (start + XLSX_XML_CHUNK_BYTES).min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            self.append_sheet_chunk(&text[start..end])?;
            start = end;
        }
        Ok(())
    }

    fn flush_sheet_buf(&mut self) -> Result<(), String> {
        if self.sheet_buf.is_empty() {
            return Ok(());
        }
        self.zip.write_all(self.sheet_buf.as_bytes()).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        self.sheet_buf.clear();
        Ok(())
    }

    fn finish(mut self) -> Result<(), String> {
        let options = xlsx_meta_options();

        self.close_sheet()?;

        self.zip.start_file("[Content_Types].xml", options).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        self.zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
"#).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        for sheet in 1..=self.sheet {
            writeln!(
                self.zip,
                r#"<Override PartName="/xl/worksheets/sheet{sheet}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
            ).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        }
        self.zip.write_all(br#"<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
<Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>
</Types>"#).map_err(|e| format!("写入 XLSX 失败: {e}"))?;

        self.zip.start_file("_rels/.rels", options).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        self.zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/>
</Relationships>"#).map_err(|e| format!("写入 XLSX 失败: {e}"))?;

        self.zip.start_file("xl/_rels/workbook.xml.rels", options).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        self.zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
"#).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        for sheet in 1..=self.sheet {
            writeln!(
                self.zip,
                r#"<Relationship Id="rId{sheet}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{sheet}.xml"/>"#
            ).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        }
        writeln!(
            self.zip,
            r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
            self.sheet + 1,
        ).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        self.zip.write_all(b"</Relationships>").map_err(|e| format!("写入 XLSX 失败: {e}"))?;

        self.zip.start_file("xl/workbook.xml", options).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        self.zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<sheets>"#).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        for (index, name) in self.sheet_names.iter().enumerate() {
            let sheet = index + 1;
            let mut escaped_name = String::with_capacity(name.len());
            push_xml_text(&mut escaped_name, name);
            write!(
                self.zip,
                r#"<sheet name="{escaped_name}" sheetId="{sheet}" r:id="rId{sheet}"/>"#
            ).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        }
        self.zip.write_all(b"</sheets></workbook>").map_err(|e| format!("写入 XLSX 失败: {e}"))?;

        self.zip.start_file("xl/styles.xml", options).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        self.zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>
<fills count="1"><fill><patternFill patternType="none"/></fill></fills>
<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs>
</styleSheet>"#).map_err(|e| format!("写入 XLSX 失败: {e}"))?;

        self.zip.start_file("docProps/core.xml", options).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        self.zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:creator>DBterm</dc:creator></cp:coreProperties>"#).map_err(|e| format!("写入 XLSX 失败: {e}"))?;

        self.zip.start_file("docProps/app.xml", options).map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        self.zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>DBterm</Application></Properties>"#).map_err(|e| format!("写入 XLSX 失败: {e}"))?;

        let mut writer = self.zip.finish().map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        writer.flush().map_err(|e| format!("写入 XLSX 失败: {e}"))?;
        Ok(())
    }
}

fn validate_xlsx_sheet_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.encode_utf16().count() > 31
        || name.starts_with('\'')
        || name.ends_with('\'')
        || name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '[' | ']' | ':' | '*' | '?' | '/' | '\\')
        })
    {
        return Err("XLSX 工作表名称无效".into());
    }
    Ok(())
}

fn xlsx_sheet_options() -> zip::write::SimpleFileOptions {
    zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(1))
        .large_file(true)
}

fn xlsx_meta_options() -> zip::write::SimpleFileOptions {
    zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true)
}

fn xlsx_col_ref(mut col: usize) -> String {
    let mut letters = Vec::new();
    loop {
        let rem = col % 26;
        letters.push((b'A' + rem as u8) as char);
        col /= 26;
        if col == 0 { break; }
        col -= 1;
    }
    letters.iter().rev().collect()
}

fn push_xml_text(out: &mut String, s: &str) {
    if !s.bytes().any(|b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\'' | b'_' | 0..=31))
        && !s.contains('\u{FFFE}') && !s.contains('\u{FFFF}')
    {
        out.push_str(s);
        return;
    }
    for (index,ch) in s.char_indices() {
        // Escape a literal OOXML escape prefix so Excel never interprets user
        // text such as _x0041_ as the character A.
        if ch=='_' {
            let tail=&s.as_bytes()[index..];
            if tail.len()>=7 && tail[1]==b'x' && tail[2..6].iter().all(u8::is_ascii_hexdigit) && tail[6]==b'_' {
                out.push_str("_x005F_");
                continue;
            }
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\u{0}'..='\u{8}' | '\u{B}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' => {
                // XML1.0 cannot carry these controls directly; CR also needs
                // escaping because XML parsers normalize it into LF.
                write!(out,"_x{:04X}_",ch as u32).expect("String write cannot fail");
            }
            _ => out.push(ch),
        }
    }
}

// Compatibility entry points for table and schema exports in db_extra.
pub(crate) fn mysql_export_values_checked(
    row: &sqlx::mysql::MySqlRow,
) -> Result<Vec<Option<String>>, String> {
    ExportStrategy::mysql_export_values_checked(row)
}

pub(crate) fn mysql_sql_values(row: &sqlx::mysql::MySqlRow) -> Result<Vec<String>, String> {
    ExportStrategy::mysql_sql_values(row)
}

pub(crate) async fn mysql_export_session_header(
    conn: &mut sqlx::mysql::MySqlConnection,
) -> Result<String, String> {
    ExportStrategy::mysql_export_session_header(conn).await
}

pub(crate) const MYSQL_EXPORT_SESSION_FOOTER: &str = ExportStrategy::MYSQL_EXPORT_SESSION_FOOTER;

pub(crate) async fn mysql_export_projection(
    conn: &mut sqlx::mysql::MySqlConnection,
    target: &str,
) -> Result<String, String> {
    ExportStrategy::mysql_export_projection(conn, target).await
}

pub(crate) fn pg_sql_values(row: &sqlx::postgres::PgRow) -> Result<Vec<String>, String> {
    ExportStrategy::pg_sql_values(row)
}

pub(crate) async fn pg_prepare_sql_export(conn: &mut sqlx::postgres::PgConnection) -> Result<(), String> {
    ExportStrategy::pg_prepare_sql_export(conn).await
}

pub(crate) fn sqlserver_sql_values(row: &tiberius::Row) -> Result<Vec<String>, String> {
    strategies::sqlserver::sqlserver_sql_values(row)
}

fn scaled_decimal(raw: &str, scale: usize) -> Result<String, String> {
    if scale > 76 { return Err("Decimal 小数位超出支持范围".into()); }
    let (sign, digits) = raw.strip_prefix('-').map(|s| ("-", s)).unwrap_or(("", raw));
    if !digits.bytes().all(|c| c.is_ascii_digit()) || digits.is_empty() { return Err("Decimal 数据无效".into()); }
    if scale == 0 { return Ok(format!("{sign}{digits}")); }
    let digits = format!("{:0>width$}", digits, width = (scale + 1).max(digits.len()));
    let pos = digits.len() - scale;
    Ok(format!("{sign}{}.{}", &digits[..pos], &digits[pos..]))
}

fn write_sql_literals(fmt: &RowWriter<'_>, out: &mut String, columns: &[String], values: &[String]) -> Result<(),String> {
    fmt.validate_columns(columns)?;
    if columns.len()!=values.len(){return Err("导出行与字段数量不一致，已停止导出".into());}
    if let RowWriter::Sql { table, quote, .. } = fmt {
        push_sql_insert(out, table, *quote, columns, values);
    }
    Ok(())
}

fn push_sql_insert(
    out: &mut String,
    table: &str,
    quote: IdentQuote,
    columns: &[String],
    values: &[String],
) {
    let columns = columns.iter().map(|c| quote.quote(c)).collect::<Vec<_>>().join(", ");
    out.push_str(&format!(
        "INSERT INTO {} ({columns}) VALUES ({});\n",
        quote.quote(table),
        values.join(", ")
    ));
}

fn is_xlsx_number_literal(s: &str) -> bool {
    let Ok(value)=s.parse::<f64>() else {return false;};
    if !value.is_finite() || (value!=0.0 && value.abs()<f64::MIN_POSITIVE) {return false;}
    // Excel stores numbers with at most 15 significant decimal digits. Keep
    // database bigint/decimal values outside that guarantee as inline text.
    let mantissa=s.split(['e','E']).next().unwrap_or(s);
    let digits=mantissa.bytes().filter(u8::is_ascii_digit).skip_while(|b|*b==b'0').collect::<Vec<_>>();
    if value==0.0 && digits.iter().any(|b|*b!=b'0') {return false;}
    digits.len()<=15
}

// ── 编码写入包装 ───────────────────────────────────────────────────────────────

struct EncodedWriter {
    inner: BufWriter<std::fs::File>,
    encoding: Enc,
}

enum Enc { Utf8, Gbk }

impl EncodedWriter {
    fn write_str(&mut self, s: &str) -> std::io::Result<()> {
        match self.encoding {
            Enc::Utf8 => self.inner.write_all(s.as_bytes()),
            Enc::Gbk  => {
                let (encoded, _, unmappable) = encoding_rs::GBK.encode(s);
                if unmappable { return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "导出内容包含 GBK 无法表示的字符，请选择 UTF-8")); }
                self.inner.write_all(&encoded)
            }
        }
    }
    fn flush(&mut self) -> std::io::Result<()> { self.inner.flush() }
}

fn flush_text_export_buffer(ew: &mut EncodedWriter, out: &mut String) -> Result<(), String> {
    if out.is_empty() {
        return Ok(());
    }
    ew.write_str(out).map_err(|e| format!("写入失败: {e}"))?;
    out.clear();
    Ok(())
}

// ── 流式导出核心 ──────────────────────────────────────────────────────────────

fn check_export_progress(
    rows: u64,
    cancel: &AtomicBool,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<(), String> {
    if rows % CANCEL_CHECK_INTERVAL == 0 && cancel.load(Ordering::Relaxed) {
        return Err("已取消".into());
    }
    if rows % PROGRESS_INTERVAL == 0 {
        let ms = start.elapsed().as_millis() as u64;
        let _ = app.emit(
            event,
            ExportProgressEvt {
                rows,
                elapsed_ms: ms,
                rows_per_sec: if ms > 0 { rows * 1000 / ms } else { 0 },
                file_bytes: 0,
                done: false,
                cancelled: false,
                error: None,
                phase: None,
            },
        );
    }
    Ok(())
}

fn finish_text_export_result(
    result: Result<u64, String>, ew: &mut EncodedWriter, fmt: &mut RowWriter<'_>,
    _file_path: &str, _app: &tauri::AppHandle, _event: &str, _start: Instant,
) -> Result<u64, String> {
    let rows = result?;
    finalize_text_writer(ew, fmt)?;
    Ok(rows)
}

fn finalize_text_writer(ew: &mut EncodedWriter, fmt: &mut RowWriter<'_>) -> Result<(), String> {
    let mut tail = String::new();
    fmt.write_finish_to(&mut tail);
    if !tail.is_empty() { ew.write_str(&tail).map_err(|e| format!("写入导出结尾失败: {e}"))?; }
    ew.flush().map_err(|e| format!("导出文件刷新失败: {e}"))
}

fn finish_xlsx_export_result(
    result: Result<u64, String>, xw: XlsxWriter, _file_path: &str,
    _app: &tauri::AppHandle, _event: &str, _start: Instant,
) -> Result<u64, String> {
    let rows = result?;
    xw.finish()?;
    Ok(rows)
}

struct ExportCancelRegistration {
    map: ExportCancelMap,
    task_id: String,
    flag: Arc<AtomicBool>,
}

impl Drop for ExportCancelRegistration {
    fn drop(&mut self) {
        let mut map = self.map.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if map.get(&self.task_id).is_some_and(|flag| Arc::ptr_eq(flag, &self.flag)) { map.remove(&self.task_id); }
    }
}

// ── Tauri 命令 ────────────────────────────────────────────────────────────────

/// 执行 SQL 并将结果流式写入文件
///
/// - `format`  : "csv" | "tsv" | "jsonl" | "sql"
/// - `encoding`: "utf8" | "utf8bom" | "gbk"
/// - `insert_table`: format=sql 时的目标表名
/// - `task_id` : 用于区分进度事件和取消操作
/// - 进度事件名: `export_progress_{task_id}`
#[tauri::command]
pub async fn db_stream_export(
    id: String,
    sql: String,
    file_path: String,
    format: String,
    encoding: String,
    insert_table: String,
    task_id: String,
    cancel_token: Option<String>,
    database: Option<String>,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
    cancel_map: State<'_, ExportCancelMap>,
    app: tauri::AppHandle,
) -> Result<u64, String> {
    super::db_extra::validate_path(&file_path)?;
    let config=storage.lock().map_err(|_| "读取导出连接失败")?.load()?
        .into_iter().find(|config|config.id == id).ok_or_else(||format!("连接不存在: {id}"))?;
    validate_export_readonly_sql(&config,&sql)?;
    let mut staged = StagedExport::new(&file_path)?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut map = cancel_map.lock().map_err(|_| "导出取消状态不可用")?;
        if map.contains_key(&task_id) { return Err("导出任务 ID 已在使用中".into()); }
        map.insert(task_id.clone(), Arc::clone(&cancel));
    }
    let _registration = ExportCancelRegistration { map: Arc::clone(&cancel_map), task_id: task_id.clone(), flag: Arc::clone(&cancel) };
    let event = format!("export_progress_{task_id}");
    let start = Instant::now();
    emit_export_phase(&app, &event, "query");
    let registration = cancel_token.as_ref()
        .map(|token| crate::commands::query::abort_register_for(token, &id))
        .transpose()?;
    let (_abort_guard, abort_rx) = registration.map_or((None, None), |(guard, rx)| (Some(guard), Some(rx)));
    let run = db_stream_export_staged(id, sql, staged.path.clone(), format, encoding, insert_table, task_id, database, storage, ss_pool, duck_pool, registry, app.clone(), Arc::clone(&cancel));
    let result = if let Some(mut abort_rx) = abort_rx {
        tokio::pin!(run);
        tokio::select! {
            result = &mut run => result,
            _ = &mut abort_rx => Err("导出已取消".to_string()),
        }
    } else {
        run.await
    }
        .and_then(|rows| {
            if cancel.load(Ordering::Relaxed) { return Err("已取消".into()); }
            staged.commit()?;
            Ok(rows)
        });
    let elapsed_ms = start.elapsed().as_millis() as u64;
    let (rows, cancelled, error) = match &result {
        Ok(rows) => (*rows, false, None),
        Err(error) if error == "已取消" || error == "导出已取消" => (0, true, None),
        Err(error) => (0, false, Some(error.clone())),
    };
    let _ = app.emit(&event, ExportProgressEvt { rows, elapsed_ms,
        rows_per_sec: if elapsed_ms > 0 { rows * 1000 / elapsed_ms } else { 0 },
        file_bytes: if result.is_ok() { std::fs::metadata(&file_path).map(|m| m.len()).unwrap_or(0) } else { 0 },
        done: true, cancelled, error, phase: None,
    });
    result
}

async fn db_stream_export_staged(
    id: String,
    sql: String,
    file_path: String,
    format: String,
    encoding: String,
    insert_table: String,
    task_id: String,
    database: Option<String>,
    storage: State<'_, StorageState>,
    ss_pool: State<'_, SsPool>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, DriverRegistry>,
    app: tauri::AppHandle,
    cancel: Arc<AtomicBool>,
) -> Result<u64, String> {
    let config=storage.lock().map_err(|_| "读取导出连接失败")?.load()?
        .into_iter().find(|config|config.id == id).ok_or_else(||format!("连接不存在: {id}"))?;
    validate_export_readonly_sql(&config,&sql)?;
    if format == "parquet" {
        return Err("Parquet 仅支持 DuckDB 原生流式导出".to_string());
    }
    super::db_extra::validate_path(&file_path)?;
    let path = std::path::Path::new(&file_path);
    if let Some(dir) = path.parent() {
        if !dir.exists() { return Err(format!("目录不存在: {}", dir.display())); }
    }

    let event = format!("export_progress_{task_id}");
    let start = Instant::now();

    if format == "xlsx" {
        let file = match std::fs::File::create(&file_path) {
            Ok(f) => f,
            Err(e) => {
                return Err(format!("无法创建文件: {e}"));
            }
        };

        let mut xw = match XlsxWriter::new(file) {
            Ok(w) => w,
            Err(e) => {
                std::fs::remove_file(&file_path).ok();
                return Err(e);
            }
        };

        let conn_type = storage.lock().unwrap().load().ok()
            .and_then(|cfgs| cfgs.into_iter().find(|c| c.id == id).map(|c| c.conn_type));
        let strategy = conn_type.as_ref()
            .map(|conn_type| ExportStrategy::for_format(conn_type, "xlsx"))
            .unwrap_or(ExportStrategy::Unsupported);
        if strategy == ExportStrategy::SqlServer {
            let mut cfg = storage.lock().unwrap().load()?
                .into_iter().find(|c| c.id == id)
                .ok_or_else(|| format!("连接不存在: {id}"))?;
            let _ = prepare_native_export_target(&mut cfg, database.as_deref())?;
            let result = strategies::sqlserver::export_xlsx(&id, &cfg, &sql, &ss_pool, &mut xw, &cancel, &app, &event, start).await;

            return finish_xlsx_export_result(result, xw, &file_path, &app, &event, start);
        }
        if strategy == ExportStrategy::ClickHouse {
            let mut cfg = storage.lock().unwrap().load()?
                .into_iter().find(|c| c.id == id)
                .ok_or_else(|| format!("连接不存在: {id}"))?;
            let _ = prepare_native_export_target(&mut cfg, database.as_deref())?;
            let result = if crate::commands::clickhouse_tcp::use_tcp(&cfg) {
                strategies::clickhouse::export_xlsx_tcp(&cfg, &sql, &mut xw, &cancel, &app, &event, start).await
            } else {
                strategies::clickhouse::export_xlsx_http(&cfg, &sql, &mut xw, &cancel, &app, &event, start).await
            };

            return finish_xlsx_export_result(result, xw, &file_path, &app, &event, start);
        }
        if strategy == ExportStrategy::Duckdb {
            let mut cfg = storage.lock().unwrap().load()?
                .into_iter().find(|c| c.id == id)
                .ok_or_else(|| format!("连接不存在: {id}"))?;
            let selected_target = prepare_native_export_target(&mut cfg, database.as_deref())?;
            let result = strategies::duckdb::export_xlsx_via_temp_csv(
                &id, &cfg, &sql, &duck_pool, &registry, selected_target, &task_id, &mut xw, &cancel, &app, &event, start
            ).await;

            return finish_xlsx_export_result(result, xw, &file_path, &app, &event, start);
        }
        if strategy == ExportStrategy::Oracle {
            let mut cfg = storage.lock().unwrap().load()?
                .into_iter().find(|c| c.id == id)
                .ok_or_else(|| format!("连接不存在: {id}"))?;
            let selected_target = prepare_native_export_target(&mut cfg, database.as_deref())?;
            let result = strategies::oracle::export_xlsx(cfg, &sql, &registry, selected_target, &mut xw, &cancel, &app, &event, start).await;

            return finish_xlsx_export_result(result, xw, &file_path, &app, &event, start);
        }

        let mut conn = match strategies::connections::open_conn(&id, &storage, database.as_deref(), &sql).await {
            Ok(c) => c,
            Err(e) => {
                std::fs::remove_file(&file_path).ok();
                return Err(e);
            }
        };

        let result = match &mut conn {
            DbConn::MySql(c, _t) => ExportStrategy::mysql_export_xlsx(c, &sql, &mut xw, &cancel, &app, &event, start).await,
            DbConn::Pg(c, _t)    => ExportStrategy::pg_export_xlsx(c, &sql, &mut xw, &cancel, &app, &event, start).await,
            DbConn::Sqlite(c)    => ExportStrategy::sqlite_export_xlsx(c, &sql, &mut xw, &cancel, &app, &event, start).await,
        };



        return finish_xlsx_export_result(result, xw, &file_path, &app, &event, start);
    }

    // 建立文件（出错时不留残留）
    let file = match std::fs::File::create(&file_path) {
        Ok(f) => f,
        Err(e) => {
            return Err(format!("无法创建文件: {e}"));
        }
    };

    let enc = match encoding.as_str() {
        "gbk" => Enc::Gbk,
        _     => Enc::Utf8,
    };
    let mut ew = EncodedWriter { inner: BufWriter::with_capacity(1024 * 1024, file), encoding: enc };

    // UTF-8 BOM（utf8bom 编码模式）
    if encoding == "utf8bom" {
        if let Err(e) = ew.inner.write_all(b"\xEF\xBB\xBF") {

            std::fs::remove_file(&file_path).ok();
            return Err(format!("写入失败: {e}"));
        }
    }

    // SQL 格式需按源连接方言选择标识符引号；查不到连接时回退双引号（更通用）
    let ident_quote = {
        let ct = storage.lock().unwrap().load().ok()
            .and_then(|cfgs| cfgs.into_iter().find(|c| c.id == id).map(|c| c.conn_type));
        ct.as_ref()
            .map(ExportStrategy::for_conn_type)
            .unwrap_or(ExportStrategy::Unsupported)
            .identifier_quote()
    };

    // 选择格式
    let mut fmt: RowWriter = match format.as_str() {
        "tsv"  => RowWriter::Csv { sep: b'\t' },
        "jsonl"=> RowWriter::Jsonl,
        "json" => RowWriter::Json { wrote_any: false },
        "md"   => RowWriter::Md,
        "sql"  => RowWriter::Sql { table: &insert_table, quote: ident_quote },
        _      => RowWriter::Csv { sep: b',' },  // csv (default)
    };

    let conn_type = storage.lock().unwrap().load().ok()
        .and_then(|cfgs| cfgs.into_iter().find(|c| c.id == id).map(|c| c.conn_type));
    let strategy = conn_type.as_ref()
        .map(|conn_type| ExportStrategy::for_format(conn_type, &format))
        .unwrap_or(ExportStrategy::Unsupported);
    if strategy == ExportStrategy::SqlServer {
        let mut cfg = storage.lock().unwrap().load()?
            .into_iter().find(|c| c.id == id)
            .ok_or_else(|| format!("连接不存在: {id}"))?;
        let _ = prepare_native_export_target(&mut cfg, database.as_deref())?;
        let result = strategies::sqlserver::export_text(&id, &cfg, &sql, &ss_pool, &mut ew, &mut fmt, &cancel, &app, &event, start).await;

        return finish_text_export_result(result, &mut ew, &mut fmt, &file_path, &app, &event, start);
    }
    if strategy == ExportStrategy::ClickHouse {
        let mut cfg = storage.lock().unwrap().load()?
            .into_iter().find(|c| c.id == id)
            .ok_or_else(|| format!("连接不存在: {id}"))?;
        let _ = prepare_native_export_target(&mut cfg, database.as_deref())?;
        let result = if crate::commands::clickhouse_tcp::use_tcp(&cfg) {
            strategies::clickhouse::export_text_tcp(&cfg, &sql, &mut ew, &mut fmt, &cancel, &app, &event, start).await
        } else {
            strategies::clickhouse::export_text_http(&cfg, &sql, &mut ew, &mut fmt, &cancel, &app, &event, start).await
        };

        return finish_text_export_result(result, &mut ew, &mut fmt, &file_path, &app, &event, start);
    }
    if strategy == ExportStrategy::Duckdb {
        let mut cfg = storage.lock().unwrap().load()?
            .into_iter().find(|c| c.id == id)
            .ok_or_else(|| format!("连接不存在: {id}"))?;
        let selected_target = prepare_native_export_target(&mut cfg, database.as_deref())?;
        let result = strategies::duckdb::export_via_temp_csv(
            &id, &cfg, &sql, &duck_pool, &registry, selected_target, &task_id, &mut ew, &mut fmt, &cancel, &app, &event, start
        ).await;

        return finish_text_export_result(result, &mut ew, &mut fmt, &file_path, &app, &event, start);
    }
    if strategy == ExportStrategy::Oracle {
        let mut cfg = storage.lock().unwrap().load()?
            .into_iter().find(|c| c.id == id)
            .ok_or_else(|| format!("连接不存在: {id}"))?;
        let selected_target = prepare_native_export_target(&mut cfg, database.as_deref())?;
        let result = strategies::oracle::export_text(cfg, &sql, &registry, selected_target, &mut ew, &mut fmt, &cancel, &app, &event, start).await;

        return finish_text_export_result(result, &mut ew, &mut fmt, &file_path, &app, &event, start);
    }

    // 建立 DB 连接
    let mut conn = match strategies::connections::open_conn(&id, &storage, database.as_deref(), &sql).await {
        Ok(c) => c,
        Err(e) => {
            std::fs::remove_file(&file_path).ok();
            return Err(e);
        }
    };

    // 流式导出
    let result = match &mut conn {
        DbConn::MySql(c, _t) => ExportStrategy::mysql_export_text(c, &sql, &mut ew, &mut fmt, &cancel, &app, &event, start).await,
        DbConn::Pg(c, _t)    => ExportStrategy::pg_export_text(c, &sql, &mut ew, &mut fmt, &cancel, &app, &event, start).await,
        DbConn::Sqlite(c)    => ExportStrategy::sqlite_export_text(c, &sql, &mut ew, &mut fmt, &cancel, &app, &event, start).await,
    };



    finish_text_export_result(result, &mut ew, &mut fmt, &file_path, &app, &event, start)
}

/// 取消正在进行的导出任务
#[tauri::command]
pub async fn db_cancel_export(
    task_id: String,
    cancel_map: State<'_, ExportCancelMap>,
) -> Result<(), String> {
    if let Some(flag) = cancel_map.lock().unwrap().get(&task_id) {
        flag.store(true, Ordering::Relaxed);
    }
    Ok(())
}

/// 与实际导入共用CSV/TSV解码器，返回第一条逻辑记录（支持引号和换行）。
#[tauri::command]
pub async fn read_delimited_file_header(path: String, format: String) -> Result<Vec<String>, String> {
    super::db_extra::validate_path(&path)?;
    let file = std::fs::File::open(&path).map_err(|e| format!("无法读取文件: {e}"))?;
    super::import_records::header(std::io::BufReader::new(file), &format)
}

/// 读取文件第一行（供 ImportDialog CSV 字段映射预览用）
#[tauri::command]
pub async fn read_file_first_line(path: String) -> Result<String, String> {
    use std::io::{BufRead, BufReader};
    super::db_extra::validate_path(&path)?;
    let p = std::path::Path::new(&path);
    let file = std::fs::File::open(p).map_err(|e| format!("无法读取文件: {e}"))?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| format!("读取失败: {e}"))?;
    Ok(line.trim_end_matches(['\n', '\r']).to_string())
}

#[cfg(test)]
mod archive_tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn cached_text_export_commits_atomically_and_abort_keeps_destination() {
        let path = std::env::temp_dir().join(format!(
            "dbterm-cached-export-{}.txt",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::write(&path, b"original").unwrap();
        let path = path.to_string_lossy().into_owned();
        let first = format!("cached{}", uuid::Uuid::new_v4().simple());
        begin_cached_text_export(first.clone(), path.clone()).unwrap();
        append_cached_text_export(first.clone(), "part one\n".into()).unwrap();
        append_cached_text_export(first.clone(), "part two\n".into()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        finish_cached_text_export(first).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"part one\npart two\n");

        let second = format!("cached{}", uuid::Uuid::new_v4().simple());
        begin_cached_text_export(second.clone(), path.clone()).unwrap();
        append_cached_text_export(second.clone(), "partial".into()).unwrap();
        abort_cached_text_export(second).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"part one\npart two\n");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cached_text_export_rejects_oversized_chunks_without_corrupting_session() {
        let path = std::env::temp_dir().join(format!(
            "dbterm-cached-export-limit-{}.txt",
            uuid::Uuid::new_v4().simple()
        ));
        let path = path.to_string_lossy().into_owned();
        let export_id = format!("cached{}", uuid::Uuid::new_v4().simple());
        begin_cached_text_export(export_id.clone(), path.clone()).unwrap();
        assert!(append_cached_text_export(
            export_id.clone(),
            "x".repeat(MAX_CACHED_TEXT_EXPORT_CHUNK_BYTES + 1)
        )
        .is_err());
        append_cached_text_export(export_id.clone(), "complete".into()).unwrap();
        finish_cached_text_export(export_id).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"complete");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cached_xlsx_export_streams_rows_and_abort_preserves_destination() {
        let path = std::env::temp_dir().join(format!(
            "dbterm-cached-xlsx-{}.xlsx",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::write(&path, b"original").unwrap();
        let path = path.to_string_lossy().into_owned();
        let export_id = format!("xlsx{}", uuid::Uuid::new_v4().simple());
        begin_cached_xlsx_export(
            export_id.clone(),
            path.clone(),
            vec!["id".into(), "value".into()],
        )
        .unwrap();
        append_cached_xlsx_export(
            export_id.clone(),
            vec![vec!["1".into(), "第一行".into()], vec!["2".into(), "第二行".into()]],
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        let file_bytes = finish_cached_xlsx_export(export_id).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), file_bytes);
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut workbook = String::new();
        archive
            .by_name("xl/workbook.xml")
            .unwrap()
            .read_to_string(&mut workbook)
            .unwrap();
        assert!(workbook.contains(r#"name="查询结果""#));
        let mut sheet = String::new();
        archive
            .by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut sheet)
            .unwrap();
        assert!(sheet.contains("第一行"));
        assert!(sheet.contains("第二行"));

        let committed = std::fs::read(&path).unwrap();
        let abort_id = format!("xlsx{}", uuid::Uuid::new_v4().simple());
        begin_cached_xlsx_export(abort_id.clone(), path.clone(), vec!["id".into()]).unwrap();
        append_cached_xlsx_export(abort_id.clone(), vec![vec!["partial".into()]]).unwrap();
        abort_cached_xlsx_export(abort_id).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), committed);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cached_xlsx_export_streams_multiple_named_sheets() {
        let path = std::env::temp_dir().join(format!(
            "dbterm-cached-xlsx-multi-{}.xlsx",
            uuid::Uuid::new_v4().simple()
        ));
        let path = path.to_string_lossy().into_owned();
        let export_id = format!("xlsx{}", uuid::Uuid::new_v4().simple());
        begin_cached_xlsx_multi_export(
            export_id.clone(),
            path.clone(),
            vec!["id".into()],
        )
        .unwrap();
        append_cached_xlsx_export(export_id.clone(), vec![vec!["first".into()]]).unwrap();
        append_cached_xlsx_sheet(
            export_id.clone(),
            "结果2".into(),
            vec!["name".into()],
        )
        .unwrap();
        append_cached_xlsx_export(export_id.clone(), vec![vec!["second".into()]]).unwrap();
        finish_cached_xlsx_export(export_id).unwrap();

        let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut workbook = String::new();
        archive
            .by_name("xl/workbook.xml")
            .unwrap()
            .read_to_string(&mut workbook)
            .unwrap();
        assert!(workbook.contains(r#"name="结果1""#));
        assert!(workbook.contains(r#"name="结果2""#));
        let mut second_sheet = String::new();
        archive
            .by_name("xl/worksheets/sheet2.xml")
            .unwrap()
            .read_to_string(&mut second_sheet)
            .unwrap();
        assert!(second_sheet.contains(">name<"));
        assert!(second_sheet.contains(">second<"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn xlsx_large_cells_keep_xml_exact_while_sheet_buffer_stays_bounded() {
        let path = std::env::temp_dir().join(format!(
            "dbterm-xlsx-large-cell-{}.xlsx",
            uuid::Uuid::new_v4().simple()
        ));
        let file = std::fs::File::create(&path).unwrap();
        let mut writer = XlsxWriter::new(file).unwrap();
        writer
            .write_header(&[Some("value".into()), Some("numeric".into())])
            .unwrap();

        let value = format!("{}😀<&_x0041_{}", "x".repeat(3 * 1024 * 1024), "y".repeat(3 * 1024 * 1024));
        let number = "7".repeat(5 * 1024 * 1024);
        writer
            .write_row_cells(&[
                Some(XlsxCell::Text(Cow::Borrowed(&value))),
                Some(XlsxCell::Number(Cow::Borrowed(&number))),
            ])
            .unwrap();
        assert!(writer.max_sheet_buf_len <= XLSX_SHEET_FLUSH_BYTES + 64 * 1024);
        writer.finish().unwrap();

        let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut sheet = String::new();
        archive
            .by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut sheet)
            .unwrap();
        assert!(sheet.contains(&format!(
            "{}😀&lt;&amp;_x005F_x0041_{}",
            "x".repeat(3 * 1024 * 1024),
            "y".repeat(3 * 1024 * 1024)
        )));
        assert!(sheet.contains(&format!("<v>{number}</v>")));
        std::fs::remove_file(path).unwrap();
    }

    fn export_route_config(kind: &str) -> crate::models::ConnConfig {
        serde_json::from_value(serde_json::json!({
            "id":"export-routing-test","name":"test only","type":kind,
            "host":"db.internal","port":5433,"username":"saved-user",
            "database":"physical_db","filePath":"/tmp/original.sqlite",
            "useSsl":true,"readOnly":true,"createdAt":0,"updatedAt":0,
            "extraJson":serde_json::json!({"pgSearchPath":"saved","sslMode":"verify-full","sshHost":"jump.internal"}).to_string()
        })).unwrap()
    }

    #[tokio::test]
    async fn sqlite_export_readonly_blocks_temp_writes_on_actual_connection() {
        use sqlx::Connection;
        let temp=std::env::temp_dir().join(format!("dbterm-readonly-export-{}.db",uuid::Uuid::new_v4().simple()));
        std::fs::File::create(&temp).unwrap();
        let mut config=export_route_config("sqlite");
        config.file_path=Some(temp.to_string_lossy().into_owned());
        let mut evidence=Vec::new();
        for mode in ["global","sqliteReadonly","sqliteImmutable"] {
            config.read_only=Some(mode == "global");
            config.extra_json=Some(if mode == "global" { "{}".into() } else { serde_json::json!({mode:true}).to_string() });
            let mut connection=strategies::connections::open_sqlite_export_connection(&config).await.unwrap();
            let query_only:i64=sqlx::query_scalar("PRAGMA query_only").fetch_one(&mut connection).await.unwrap();
            let write=sqlx::query("CREATE TEMP TABLE export_bypass(v TEXT)").execute(&mut connection).await;
            connection.close().await.unwrap();
            evidence.push((mode,query_only,write.is_err()));
        }
        std::fs::remove_file(&temp).unwrap();
        for (mode,query_only,write_failed) in evidence {
            assert_eq!(query_only,1,"{mode}: SQLite export must enforce query_only, not just file mode=ro");
            assert!(write_failed,"{mode}: read-only file mode still permits TEMP writes without query_only");
        }
    }

    #[test]
    fn export_readonly_sql_guard_rejects_mutation_batches_and_hidden_writes() {
        for kind in ["sqlite","mysql","postgres","sqlServer","clickHouse","duckdb","oracle"] {
            let mut config=export_route_config(kind);
            for sql in ["DELETE FROM t","SELECT 1; DELETE FROM t","WITH x AS (SELECT 1) DELETE FROM t","EXPLAIN ANALYZE DELETE FROM t","PRAGMA query_only=OFF","ATTACH DATABASE 'x' AS y","SELECT * INTO backup FROM t","SELECT 1 /*! INTO OUTFILE '/tmp/no' */"] {
                assert!(validate_export_readonly_sql(&config,sql).is_err(),"{kind}: {sql}");
            }
            for sql in ["SELECT id FROM t","SELECT 'text; -- literal' AS v;","WITH x AS (SELECT 1) SELECT * FROM x"] {
                assert!(validate_export_readonly_sql(&config,sql).is_ok(),"{kind}: {sql}");
            }
            config.read_only=Some(false);
            assert!(validate_export_readonly_sql(&config,"DELETE FROM t").is_ok());
        }
    }

    #[test]
    fn export_selected_target_preserves_pg_database_and_security_config() {
        for kind in ["postgres","kingBase","openGauss"] {
            let mut config = export_route_config(kind);
            let saved = config.clone();
            let target = prepare_export_target(&mut config, Some("a\"b;SELECT 1")).unwrap();
            assert_eq!(target.as_deref(), Some("\"a\"\"b;SELECT 1\""));
            assert_eq!(config.database, saved.database);
            assert_eq!(config.host, saved.host);
            assert_eq!(config.port, saved.port);
            assert_eq!(config.username, saved.username);
            assert_eq!(config.use_ssl, saved.use_ssl);
            assert_eq!(config.read_only, saved.read_only);
            let extra:serde_json::Value=serde_json::from_str(config.extra_json.as_deref().unwrap()).unwrap();
            assert_eq!(extra["sslMode"],"verify-full");
            assert_eq!(extra["sshHost"],"jump.internal");
            assert_eq!(extra["pgSearchPath"],"saved");
            let mut actual=serde_json::to_value(&config).unwrap();
            actual["extraJson"]=serde_json::to_value(saved.extra_json.clone()).unwrap();
            assert_eq!(actual,serde_json::to_value(&saved).unwrap());
        }
    }

    #[test]
    fn export_selected_target_routes_mysql_database_and_rejects_sqlite_attachments() {
        for kind in ["mysql","mariadb","tidb","oceanBase"] {
            let mut config=export_route_config(kind);
            assert_eq!(prepare_export_target(&mut config,Some("target_db")).unwrap(),None);
            assert_eq!(config.database.as_deref(),Some("target_db"));
        }
        let mut config=export_route_config("sqlite");
        let saved=serde_json::to_value(&config).unwrap();
        assert_eq!(prepare_export_target(&mut config,Some("main")).unwrap(),None);
        assert_eq!(serde_json::to_value(&config).unwrap(),saved);
        assert!(prepare_export_target(&mut config,Some("attached")).unwrap_err().contains("main"));
    }

    #[test]
    fn export_selected_target_none_keeps_saved_target_and_invalid_schema_refuses() {
        let mut config=export_route_config("postgres");
        let saved=serde_json::to_value(&config).unwrap();
        assert_eq!(prepare_export_target(&mut config,None).unwrap(),None);
        assert_eq!(serde_json::to_value(&config).unwrap(),saved);
        assert!(prepare_export_target(&mut config,Some("bad\nname")).is_err());
        prepare_export_target(&mut config,Some("selected_schema")).unwrap();
        assert_eq!(prepare_export_target(&mut config,None).unwrap(),None);
        let extra:serde_json::Value=serde_json::from_str(config.extra_json.as_deref().unwrap()).unwrap();
        assert!(extra.get("__dbtermSelectedQuerySchema").is_none());
        assert_eq!(config.database.as_deref(),Some("physical_db"));
    }

    #[test]
    fn native_export_target_preserves_oracle_service_and_duck_file_but_routes_physical_databases() {
        for kind in ["oracle","duckdb"] {
            let mut config=export_route_config(kind);
            let saved=config.clone();
            assert_eq!(prepare_native_export_target(&mut config,Some("selected_owner")).unwrap().as_deref(),Some("selected_owner"));
            assert_eq!(config.database,saved.database);
            assert_eq!(config.file_path,saved.file_path);
            assert_eq!(config.host,saved.host);
            assert_eq!(config.username,saved.username);
            assert_eq!(config.use_ssl,saved.use_ssl);
        }
        for kind in ["sqlServer","clickHouse"] {
            let mut config=export_route_config(kind);
            assert_eq!(prepare_native_export_target(&mut config,Some("selected_db")).unwrap(),None);
            assert_eq!(config.database.as_deref(),Some("selected_db"));
        }
    }

    #[test]
    fn duckdb_temp_csv_paths_are_unique_and_cleanup_on_drop() {
        let first = strategies::duckdb::DuckDbTempCsv::new().unwrap();
        let second = strategies::duckdb::DuckDbTempCsv::new().unwrap();
        assert_ne!(first.directory, second.directory);
        assert_ne!(first.path, second.path);
        assert_eq!(first.path.parent(), Some(first.directory.as_path()));
        assert!(!first.path.exists());
        std::fs::write(&first.path, b"sensitive export").unwrap();
        let directory = first.directory.clone();
        drop(first);
        assert!(!directory.exists());
        assert!(second.directory.exists());
    }

    #[test]
    fn duckdb_temp_csv_cleans_up_early_error_and_unwind() {
        let mut failed_directory = None;
        let result = (|| -> Result<(), String> {
            let temp = strategies::duckdb::DuckDbTempCsv::new()?;
            failed_directory = Some(temp.directory.clone());
            std::fs::write(&temp.path, b"partial").unwrap();
            Err("simulated COPY error".into())
        })();
        assert!(result.is_err());
        assert!(!failed_directory.unwrap().exists());
        let mut panic_directory = None;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let temp = strategies::duckdb::DuckDbTempCsv::new().unwrap();
            panic_directory = Some(temp.directory.clone());
            std::fs::write(&temp.path, b"partial").unwrap();
            panic!("simulated export panic");
        }));
        assert!(result.is_err());
        assert!(!panic_directory.unwrap().exists());
    }

    #[cfg(unix)]
    #[test]
    fn duckdb_temp_csv_directory_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let temp = strategies::duckdb::DuckDbTempCsv::new().unwrap();
        assert_eq!(std::fs::metadata(&temp.directory).unwrap().permissions().mode() & 0o777, 0o700);
    }

    pub(super) fn unique_id(label: &str) -> String {
        format!("{label}-{}-{}", std::process::id(), chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0))
    }

    #[test]
    fn export_workspaces_are_unique_and_preserve_existing_contents() {
        let task = unique_id("workspace-repeat");
        let first = db_create_export_workspace(task.clone()).unwrap();
        let marker = std::path::Path::new(&first).join("keep");
        std::fs::write(&marker, b"original").unwrap();
        let second = db_create_export_workspace(task).unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(&marker).unwrap(), b"original");
        db_cleanup_export_workspace(first).unwrap();
        db_cleanup_export_workspace(second).unwrap();
    }

    #[test]
    fn export_cleanup_rejects_nested_temp_directories() {
        let workspace = db_create_export_workspace(unique_id("nested-cleanup")).unwrap();
        let nested = std::path::Path::new(&workspace).join("dbterm-export-nested");
        std::fs::create_dir(&nested).unwrap();
        assert!(db_cleanup_export_workspace(nested.to_string_lossy().into_owned()).is_err());
        assert!(nested.exists());
        db_cleanup_export_workspace(workspace).unwrap();
    }

    #[test]
    fn gbk_export_rejects_unmappable_characters_without_writing_replacements() {
        let destination = std::env::temp_dir().join(format!("{}.txt", unique_id("gbk")));
        let mut writer = EncodedWriter { inner: BufWriter::new(std::fs::File::create(&destination).unwrap()), encoding: Enc::Gbk };
        assert!(writer.write_str("中文😀").is_err());
        writer.flush().unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"");
        drop(writer);
        std::fs::remove_file(destination).unwrap();
    }

    #[test]
    fn staged_exports_preserve_existing_destination_on_failure_and_commit_on_success() {
        let destination = std::env::temp_dir().join(format!("{}.txt", unique_id("staging")));
        std::fs::write(&destination, b"original").unwrap();
        let abandoned;
        {
            let staged = StagedExport::new(destination.to_str().unwrap()).unwrap();
            abandoned = staged.path.clone();
            std::fs::write(&staged.path, b"partial").unwrap();
        }
        assert!(!std::path::Path::new(&abandoned).exists());
        assert_eq!(std::fs::read(&destination).unwrap(), b"original");
        let mut staged = StagedExport::new(destination.to_str().unwrap()).unwrap();
        std::fs::write(&staged.path, b"complete").unwrap();
        staged.commit().unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"complete");
        std::fs::remove_file(destination).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn staged_export_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let destination = std::env::temp_dir().join(unique_id("export-permissions"));
        let staged = StagedExport::new(destination.to_str().unwrap()).unwrap();
        let mode = std::fs::metadata(&staged.path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0);
    }

    #[test]
    fn final_text_tail_and_buffer_flush_errors_propagate() {
        let path = std::env::temp_dir().join(format!("{}.txt", unique_id("flush")));
        std::fs::write(&path, b"original").unwrap();
        // A read-only file produces a real write error without special devices.
        let mut tail_writer = EncodedWriter { inner: BufWriter::with_capacity(0, std::fs::File::open(&path).unwrap()), encoding: Enc::Utf8 };
        assert!(finalize_text_writer(&mut tail_writer, &mut RowWriter::Json { wrote_any: true }).unwrap_err().contains("结尾"));
        let mut flush_writer = EncodedWriter { inner: BufWriter::new(std::fs::File::open(&path).unwrap()), encoding: Enc::Utf8 };
        flush_writer.write_str("buffered").unwrap();
        assert!(finalize_text_writer(&mut flush_writer, &mut RowWriter::Csv { sep: b',' }).unwrap_err().contains("刷新"));
        drop(tail_writer); drop(flush_writer);
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cancellation_registration_cleans_up_early_returns_without_removing_replacements() {
        let map: ExportCancelMap = Arc::new(Mutex::new(HashMap::new()));
        let flag = Arc::new(AtomicBool::new(false));
        map.lock().unwrap().insert("task".into(), Arc::clone(&flag));
        { let _registration = ExportCancelRegistration { map: Arc::clone(&map), task_id: "task".into(), flag: Arc::clone(&flag) }; }
        assert!(map.lock().unwrap().is_empty());
        let replacement = Arc::new(AtomicBool::new(false));
        map.lock().unwrap().insert("task".into(), Arc::clone(&replacement));
        { let _registration = ExportCancelRegistration { map: Arc::clone(&map), task_id: "task".into(), flag }; }
        assert!(Arc::ptr_eq(map.lock().unwrap().get("task").unwrap(), &replacement));
    }

    #[test]
    fn archive_failure_keeps_existing_output_and_removes_staging_file() {
        let directory = db_create_export_workspace(unique_id("archive-failure")).unwrap();
        let destination = std::path::Path::new(&directory).join("existing.zip");
        std::fs::write(&destination, b"original").unwrap();
        let result = db_pack_export_archive(destination.to_string_lossy().into_owned(), directory.clone(),
            vec![ArchiveEntry { name: "../escape.sql".into(), header: String::new(), source_path: None, binary: false }], Some(false));
        assert!(result.is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
        db_cleanup_export_workspace(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn export_cleanup_rejects_symlink_workspace() {
        let workspace = db_create_export_workspace(unique_id("symlink-target")).unwrap();
        let link = std::env::temp_dir().join(format!("dbterm-export-{}", unique_id("symlink")));
        std::os::unix::fs::symlink(&workspace, &link).unwrap();
        assert!(db_cleanup_export_workspace(link.to_string_lossy().into_owned()).is_err());
        assert!(std::path::Path::new(&workspace).is_dir());
        std::fs::remove_file(link).unwrap();
        db_cleanup_export_workspace(workspace).unwrap();
    }

    #[test]
    fn tsv_export_preserves_tabs_newlines_quotes_and_unicode_when_read_back() {
        let columns=vec!["id".into(),"value".into()];
        let original="中文\t引号\"\n第二行\r\n结束";
        let mut writer=RowWriter::Csv {sep:b'\t'};
        let mut out=String::new();
        writer.write_header_to(&mut out,&columns).unwrap();
        writer.write_row_to(&mut out,&columns,&[Some("1".into()),Some(original.into())]).unwrap();
        let mut reader=csv::ReaderBuilder::new().delimiter(b'\t').from_reader(out.as_bytes());
        let rows=reader.records().collect::<Result<Vec<_>,_>>().unwrap();
        assert_eq!(rows.len(),1);
        assert_eq!(&rows[0][1],original);
    }

    #[test]
    fn json_export_duplicate_columns_must_not_silently_drop_first_value() {
        let mut writer=RowWriter::Jsonl;
        let mut out=String::new();
        let error=writer.write_row_to(&mut out,&["id".into(),"id".into()],&[Some("first".into()),Some("second".into())]).unwrap_err();
        assert!(error.contains("重复列名"));
        assert!(out.is_empty(),"invalid results must emit no partial row");
        writer.write_row_to(&mut out,&["source_id".into(),"target_id".into()],&[Some("first".into()),Some("second".into())]).unwrap();
        let object:serde_json::Value=serde_json::from_str(&out).unwrap();
        assert_eq!(object.as_object().unwrap().len(),2);
        assert_eq!(object["source_id"],"first");
        assert_eq!(object["target_id"],"second");
    }

    #[test]
    fn export_rejects_ambiguous_object_keys_but_preserves_positional_formats() {
        let columns=vec!["id".into(),"id".into()];
        for mut writer in [RowWriter::Jsonl,RowWriter::Json {wrote_any:false},RowWriter::Sql {table:"t",quote:ExportStrategy::Postgres.identifier_quote()}] {
            let mut out=String::new();
            assert!(writer.write_header_to(&mut out,&columns).is_err());
            assert!(out.is_empty());
        }
        let mut mysql=RowWriter::Sql {table:"t",quote:ExportStrategy::Mysql.identifier_quote()};
        assert!(mysql.write_header_to(&mut String::new(),&["id".into(),"ID".into()]).is_err());
        let mut csv=RowWriter::Csv {sep:b','};
        let mut out=String::new();
        csv.write_header_to(&mut out,&columns).unwrap();
        csv.write_row_to(&mut out,&columns,&[Some("first".into()),Some("second".into())]).unwrap();
        assert!(out.contains("first,second"));
        let original=out.clone();
        assert!(csv.write_row_to(&mut out,&columns,&[Some("only".into())]).is_err());
        assert_eq!(out,original);
    }

    #[tokio::test]
    async fn sqlite_duplicate_projection_fails_before_replacing_existing_json_export() {
        use sqlx::{Connection,Column,Row};
        let mut conn=sqlx::SqliteConnection::connect("sqlite::memory:").await.unwrap();
        let row=sqlx::query("SELECT 'first' AS id,'second' AS id").fetch_one(&mut conn).await.unwrap();
        let columns=row.columns().iter().map(|c|c.name().to_string()).collect::<Vec<_>>();
        let destination=std::env::temp_dir().join(format!("{}.jsonl",unique_id("duplicate")));
        std::fs::write(&destination,"original").unwrap();
        {
            let staged=StagedExport::new(destination.to_str().unwrap()).unwrap();
            let mut writer=RowWriter::Jsonl;
            let mut out=String::new();
            let values=(0..row.len()).map(|i|row.try_get::<Option<String>,_>(i).unwrap()).collect::<Vec<_>>();
            assert!(writer.write_row_to(&mut out,&columns,&values).is_err());
            assert!(out.is_empty());
            drop(staged);
        }
        assert_eq!(std::fs::read_to_string(&destination).unwrap(),"original");
        std::fs::remove_file(destination).unwrap();
    }

    #[test]
    fn xlsx_numeric_cells_do_not_round_large_database_identifiers_or_decimals() {
        for value in ["18446744073709551615","9223372036854775807","123456789012345.12345678","1e-320","1e999","0.1234567890123456"] {
            assert!(!is_xlsx_number_literal(value),"{value} must be preserved as text");
        }
        for value in ["12345.67","-12","0","0.000000000000001","1.25e10"] {
            assert!(is_xlsx_number_literal(value),"ordinary numeric value {value} should remain numeric");
        }
    }

    #[test]
    fn xlsx_text_preserves_controls_and_literal_ooxml_escape_sequences() {
        let mut out=String::new();
        push_xml_text(&mut out,"a\0b\rc_x0041_\u{ffff}&");
        assert_eq!(out,"a_x0000_b_x000D_c_x005F_x0041__xFFFF_&amp;");
    }

    #[test]
    fn xlsx_rejects_column_overflow_and_row_shape_without_publishing_cells() {
        let path=std::env::temp_dir().join(format!("{}.xlsx",unique_id("shape")));
        let mut writer=XlsxWriter::new(std::fs::File::create(&path).unwrap()).unwrap();
        assert!(writer.write_header(&vec![None;16385]).is_err(),"Excel maximum is 16384 columns");
        writer.write_header(&[Some("one".into()),Some("two".into())]).unwrap();
        let before=writer.row;
        assert!(writer.write_row(&[Some("missing".into())]).is_err());
        assert_eq!(writer.row,before);
        drop(writer);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn packs_one_sql_file_per_table() {
        let id = unique_id("schema-archive");
        let workspace = db_create_export_workspace(id.clone()).unwrap();
        let source = std::path::Path::new(&workspace).join("users-data.sql");
        std::fs::write(&source, "INSERT INTO users (id) VALUES ('1');\n").unwrap();
        let output = std::env::temp_dir().join(format!("{id}.zip"));

        let bytes = db_pack_export_archive(
            output.to_string_lossy().into_owned(),
            workspace,
            vec![ArchiveEntry {
                name: "tables/users.sql".into(),
                header: "CREATE TABLE users (id INTEGER);".into(),
                source_path: Some(source.to_string_lossy().into_owned()),
                binary: false,
            }],
            Some(true),
        ).unwrap();
        assert!(bytes > 0);

        let file = std::fs::File::open(&output).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        assert_eq!(archive.len(), 1);
        let mut sql = String::new();
        archive.by_name("tables/users.sql").unwrap().read_to_string(&mut sql).unwrap();
        assert!(sql.contains("CREATE TABLE users"));
        assert!(sql.contains("INSERT INTO users"));
        std::fs::remove_file(output).ok();
    }

    #[test]
    fn packs_schema_zips_inside_database_zip() {
        let id = unique_id("database-archive");
        let workspace = db_create_export_workspace(id.clone()).unwrap();
        let schema_zip = std::path::Path::new(&workspace).join("sales.zip");
        {
            let file = std::fs::File::create(&schema_zip).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("tables/orders.sql", zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"CREATE TABLE orders (id INTEGER);").unwrap();
            zip.finish().unwrap();
        }
        let output = std::env::temp_dir().join(format!("{id}.zip"));
        db_pack_export_archive(
            output.to_string_lossy().into_owned(),
            workspace,
            vec![ArchiveEntry {
                name: "sales.zip".into(), header: String::new(),
                source_path: Some(schema_zip.to_string_lossy().into_owned()), binary: true,
            }],
            Some(true),
        ).unwrap();

        let outer_file = std::fs::File::open(&output).unwrap();
        let mut outer = zip::ZipArchive::new(outer_file).unwrap();
        let mut nested_bytes = Vec::new();
        outer.by_name("sales.zip").unwrap().read_to_end(&mut nested_bytes).unwrap();
        let mut inner = zip::ZipArchive::new(std::io::Cursor::new(nested_bytes)).unwrap();
        assert!(inner.by_name("tables/orders.sql").is_ok());
        std::fs::remove_file(output).ok();
    }

    #[test]
    fn rejects_archive_path_traversal() {
        assert!(safe_archive_name("../secret.sql").is_err());
        assert!(safe_archive_name("tables/../../secret.sql").is_err());
        assert!(safe_archive_name("tables/users.sql").is_ok());
    }

    #[test]
    fn stream_sql_writer_frames_encoded_literals_with_dialect_quotes() {
        let cols = vec!["na]me".to_string(), "payload".to_string()];
        let vals = vec!["'O''Reilly\\docs'".to_string(), "0xABCD".to_string()];
        let mut sql = String::new();

        let standard = RowWriter::Sql { table: "users", quote: ExportStrategy::Postgres.identifier_quote() };
        write_sql_literals(&standard, &mut sql, &cols, &vals).unwrap();
        assert_eq!(sql, "INSERT INTO \"users\" (\"na]me\", \"payload\") VALUES ('O''Reilly\\docs', 0xABCD);\n");

        let sqlserver = RowWriter::Sql { table: "users", quote: ExportStrategy::SqlServer.identifier_quote() };
        sql.clear();
        write_sql_literals(&sqlserver, &mut sql, &cols, &vals).unwrap();
        assert_eq!(sql, "INSERT INTO [users] ([na]]me], [payload]) VALUES ('O''Reilly\\docs', 0xABCD);\n");

        let mysql = RowWriter::Sql { table: "users", quote: ExportStrategy::Mysql.identifier_quote() };
        let mysql_vals = vec!["CONVERT(X'4f275265696c6c795c646f6373' USING utf8mb4)".into(), "X'abcd'".into()];
        sql.clear();
        write_sql_literals(&mysql, &mut sql, &cols, &mysql_vals).unwrap();
        assert_eq!(sql, "INSERT INTO `users` (`na]me`, `payload`) VALUES (CONVERT(X'4f275265696c6c795c646f6373' USING utf8mb4), X'abcd');\n");

        let clickhouse = RowWriter::Sql { table: "users", quote: ExportStrategy::ClickHouse.identifier_quote() };
        sql.clear();
        write_sql_literals(&clickhouse, &mut sql, &cols, &mysql_vals).unwrap();
        assert_eq!(sql, "INSERT INTO `users` (`na]me`, `payload`) VALUES (CONVERT(X'4f275265696c6c795c646f6373' USING utf8mb4), X'abcd');\n");
    }

    #[test]
    fn xlsx_writer_rolls_over_to_new_sheet_and_repeats_header() {
        let id = unique_id("xlsx-rollover");
        let output = std::env::temp_dir().join(format!("{id}.xlsx"));
        let file = std::fs::File::create(&output).unwrap();
        let mut writer = XlsxWriter::new_with_row_limit_for_test(file, 3).unwrap();
        let header = vec![Some("id".to_string()), Some("name".to_string())];

        writer.write_header(&header).unwrap();
        writer.write_row(&[Some("1".into()), Some("Alice".into())]).unwrap();
        writer.write_row(&[Some("2".into()), Some("Bob".into())]).unwrap();
        writer.write_row(&[Some("3".into()), Some("Carol".into())]).unwrap();
        writer.finish().unwrap();

        let file = std::fs::File::open(&output).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut workbook = String::new();
        archive.by_name("xl/workbook.xml").unwrap().read_to_string(&mut workbook).unwrap();
        assert!(workbook.contains(r#"name="查询结果1""#));
        assert!(workbook.contains(r#"name="查询结果2""#));

        let mut rels = String::new();
        archive.by_name("xl/_rels/workbook.xml.rels").unwrap().read_to_string(&mut rels).unwrap();
        assert!(rels.contains("worksheets/sheet1.xml"));
        assert!(rels.contains("worksheets/sheet2.xml"));

        let mut sheet2 = String::new();
        archive.by_name("xl/worksheets/sheet2.xml").unwrap().read_to_string(&mut sheet2).unwrap();
        assert!(sheet2.contains("<row r=\"1\""));
        assert!(sheet2.contains(">id<"));
        assert!(sheet2.contains(">3<"));
        assert!(sheet2.contains(">Carol<"));
        std::fs::remove_file(output).ok();
    }

    #[test]
    fn xlsx_writer_deflates_large_worksheet_xml_to_reduce_file_size() {
        let id = unique_id("xlsx-deflated-sheet");
        let output = std::env::temp_dir().join(format!("{id}.xlsx"));
        let file = std::fs::File::create(&output).unwrap();
        let mut writer = XlsxWriter::new(file).unwrap();

        writer.write_header(&[Some("id".to_string())]).unwrap();
        let repeated = "repeated-export-value-".repeat(200);
        for _ in 0..32 {
            writer.write_row(&[Some(repeated.clone())]).unwrap();
        }
        writer.finish().unwrap();

        let (compression, row_count, compressed_is_smaller, repeated_value_present) = {
            let file = std::fs::File::open(&output).unwrap();
            let mut archive = zip::ZipArchive::new(file).unwrap();
            let mut sheet = archive.by_name("xl/worksheets/sheet1.xml").unwrap();
            let compression = sheet.compression();
            let compressed_size = sheet.compressed_size();
            let uncompressed_size = sheet.size();
            let mut xml = String::new();
            sheet.read_to_string(&mut xml).unwrap();
            (
                compression,
                xml.matches("<row r=\"").count(),
                compressed_size < uncompressed_size,
                xml.contains("repeated-export-value-"),
            )
        };
        assert_eq!(compression, zip::CompressionMethod::Deflated);
        assert_eq!(row_count, 33, "XLSX must contain the header and every data row");
        assert!(compressed_is_smaller, "XLSX worksheet should be smaller after compression");
        assert!(repeated_value_present);
        std::fs::remove_file(output).ok();
    }

    #[test]
    fn xlsx_writer_keeps_twenty_thousand_short_rows_compact() {
        let id = unique_id("xlsx-20k-compact");
        let output = std::env::temp_dir().join(format!("{id}.xlsx"));
        let file = std::fs::File::create(&output).unwrap();
        let mut writer = XlsxWriter::new(file).unwrap();
        writer
            .write_header(&[Some("id".into()), Some("value".into())])
            .unwrap();
        for index in 0..20_000 {
            writer
                .write_row(&[
                    Some(format!("row{index:06}")),
                    Some(format!("value-{index}")),
                ])
                .unwrap();
        }
        writer.finish().unwrap();

        let file_bytes = std::fs::metadata(&output).unwrap().len();
        assert!(file_bytes < 4 * 1024 * 1024, "20,000 short rows produced {file_bytes} bytes");
        let file = std::fs::File::open(&output).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut sheet = archive.by_name("xl/worksheets/sheet1.xml").unwrap();
        assert_eq!(sheet.compression(), zip::CompressionMethod::Deflated);
        let compressed_size = sheet.compressed_size();
        let uncompressed_size = sheet.size();
        let mut xml = String::new();
        sheet.read_to_string(&mut xml).unwrap();
        assert!(compressed_size < uncompressed_size);
        assert_eq!(xml.matches("<row r=\"").count(), 20_001);
        assert!(xml.contains("row000000"));
        assert!(xml.contains("value-19999"));
        std::fs::remove_file(output).ok();
    }

    #[test]
    fn xlsx_formula_like_strings_remain_text_cells() {
        let output = std::env::temp_dir().join(format!("{}.xlsx", unique_id("xlsx-formula-text")));
        let mut writer = XlsxWriter::new(std::fs::File::create(&output).unwrap()).unwrap();
        writer.write_header(&[Some("value".into())]).unwrap();
        for value in ["=1+1", "+SUM(A1)", "@SUM(A1)"] {
            writer.write_row(&[Some(value.into())]).unwrap();
        }
        writer.finish().unwrap();

        let mut archive = zip::ZipArchive::new(std::fs::File::open(&output).unwrap()).unwrap();
        let mut sheet = String::new();
        archive
            .by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut sheet)
            .unwrap();
        assert!(!sheet.contains("<f>"));
        for value in ["=1+1", "+SUM(A1)", "@SUM(A1)"] {
            assert!(sheet.contains(&format!("<t xml:space=\"preserve\">{value}</t>")));
        }
        std::fs::remove_file(output).ok();
    }

    #[test]
    fn xlsx_writer_writes_number_cells_without_inline_string_markup() {
        let id = unique_id("xlsx-number-cell");
        let output = std::env::temp_dir().join(format!("{id}.xlsx"));
        let file = std::fs::File::create(&output).unwrap();
        let mut writer = XlsxWriter::new(file).unwrap();

        writer.write_header(&[Some("amount".to_string())]).unwrap();
        writer
            .write_row_cells(&[Some(XlsxCell::Number(Cow::Borrowed("12345.67")))])
            .unwrap();
        writer.finish().unwrap();

        let file = std::fs::File::open(&output).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut sheet = String::new();
        archive.by_name("xl/worksheets/sheet1.xml").unwrap().read_to_string(&mut sheet).unwrap();
        assert!(sheet.contains(r#"<c r="A2"><v>12345.67</v></c>"#));
        assert!(!sheet.contains(r#"<c r="A2" t="inlineStr""#));
        std::fs::remove_file(output).ok();
    }

    #[test]
    fn test_safe_archive_name_valid_paths() {
        assert!(safe_archive_name("data.sql").is_ok());
        assert!(safe_archive_name("tables/users.sql").is_ok());
        assert!(safe_archive_name("schemas/public/tables/customers.sql").is_ok());
        assert!(safe_archive_name("exports/2024/backup.sql").is_ok());
    }

    #[test]
    fn test_safe_archive_name_absolute_paths() {
        assert!(safe_archive_name("/etc/passwd").is_err());
        assert!(safe_archive_name("/Users/test/file.sql").is_err());
        // Windows风格的绝对路径在非Windows系统上可能不被识别为绝对路径
        #[cfg(target_os = "windows")]
        assert!(safe_archive_name("C:\\Windows\\System32\\file.sql").is_err());
    }

    #[test]
    fn test_safe_archive_name_parent_traversal() {
        assert!(safe_archive_name("../passwords.sql").is_err());
        assert!(safe_archive_name("tables/../../secrets.sql").is_err());
        assert!(safe_archive_name("a/../b/../../../etc/passwd").is_err());
    }

    #[test]
    fn test_archive_entry_construction() {
        let entry = ArchiveEntry {
            name: "test.sql".to_string(),
            header: "CREATE TABLE test;".to_string(),
            source_path: Some("/tmp/test.sql".to_string()),
            binary: false,
        };

        assert_eq!(entry.name, "test.sql");
        assert_eq!(entry.header, "CREATE TABLE test;");
        assert_eq!(entry.source_path, Some("/tmp/test.sql".to_string()));
        assert!(!entry.binary);
    }

    #[test]
    fn test_archive_entry_binary() {
        let entry = ArchiveEntry {
            name: "image.jpg".to_string(),
            header: String::new(),
            source_path: Some("/tmp/image.jpg".to_string()),
            binary: true,
        };

        assert!(entry.binary);
        assert_eq!(entry.header, "");
    }

    #[test]
    fn test_ident_quote_double() {
        let quote = ExportStrategy::Postgres.identifier_quote();
        assert_eq!(quote.quote("tablename"), "\"tablename\"");
        assert_eq!(quote.quote("column"), "\"column\"");
        assert_eq!(quote.quote("test\"name"), "\"test\"\"name\""); // 双引号转义
    }

    #[test]
    fn test_ident_quote_backtick() {
        let quote = ExportStrategy::Mysql.identifier_quote();
        assert_eq!(quote.quote("tablename"), "`tablename`");
        assert_eq!(quote.quote("column"), "`column`");
        assert_eq!(quote.quote("test`name"), "`test``name`"); // 反引号转义
    }

    #[test]
    fn test_ident_quote_bracket() {
        let quote = ExportStrategy::SqlServer.identifier_quote();
        assert_eq!(quote.quote("tablename"), "[tablename]");
        assert_eq!(quote.quote("column"), "[column]");
        assert_eq!(quote.quote("test]name"), "[test]]name]"); // 方括号转义
    }

    #[test]
    fn test_row_writer_csv_variant() {
        let csv_writer = RowWriter::Csv { sep: b',' };
        let tsv_writer = RowWriter::Csv { sep: b'\t' };

        match csv_writer {
            RowWriter::Csv { sep } => assert_eq!(sep, b','),
            _ => panic!("Expected CSV variant"),
        }

        match tsv_writer {
            RowWriter::Csv { sep } => assert_eq!(sep, b'\t'),
            _ => panic!("Expected CSV variant with tab separator"),
        }
    }

    #[test]
    fn test_row_writer_json_variant() {
        let json_writer = RowWriter::Json { wrote_any: false };

        match json_writer {
            RowWriter::Json { wrote_any } => assert!(!wrote_any),
            _ => panic!("Expected JSON variant"),
        }
    }

    #[test]
    fn test_row_writer_jsonl_variant() {
        let jsonl_writer = RowWriter::Jsonl;

        match jsonl_writer {
            RowWriter::Jsonl => {},
            _ => panic!("Expected JSONL variant"),
        }
    }

    #[test]
    fn test_row_writer_md_variant() {
        let md_writer = RowWriter::Md;

        match md_writer {
            RowWriter::Md => {},
            _ => panic!("Expected Md variant"),
        }
    }

    #[test]
    fn test_row_writer_sql_pg() {
        let pg_writer = RowWriter::Sql {
            table: "users",
            quote: ExportStrategy::Postgres.identifier_quote(),
        };

        match pg_writer {
            RowWriter::Sql { table, quote } => {
                assert_eq!(table, "users");
                assert_eq!(quote.quote("users"), "\"users\"");
            }
            _ => panic!("Expected SQL variant"),
        }
    }

    #[test]
    fn test_row_writer_sql_mysql() {
        let mysql_writer = RowWriter::Sql {
            table: "products",
            quote: ExportStrategy::Mysql.identifier_quote(),
        };

        match mysql_writer {
            RowWriter::Sql { table, quote } => {
                assert_eq!(table, "products");
                assert_eq!(quote.quote("products"), "`products`");
            }
            _ => panic!("Expected SQL variant"),
        }
    }
}

/// 用系统文件管理器打开文件所在目录
#[tauri::command]
pub async fn reveal_in_folder(file_path: String) -> Result<(), String> {
    super::db_extra::validate_path(&file_path)?;
    let path = std::path::Path::new(&file_path);
    let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
    #[cfg(target_os = "macos")]
    std::process::Command::new("open").arg(dir).spawn().map_err(|e| e.to_string())?;
    #[cfg(target_os = "windows")]
    std::process::Command::new("explorer").arg(dir).spawn().map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    std::process::Command::new("xdg-open").arg(dir).spawn().map_err(|e| e.to_string())?;
    Ok(())
}
