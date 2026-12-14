use crate::models::ConnType;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};
use tauri::Emitter;

use super::super::{
    validate_export_readonly_sql, DriverRegistry, DuckPool, EncodedWriter, ExportProgressEvt,
    RowWriter, XlsxWriter, CANCEL_CHECK_INTERVAL, PROGRESS_INTERVAL,
};

pub(super) fn supports(conn_type: &ConnType) -> bool {
    matches!(conn_type, ConnType::Duckdb)
}

async fn copy_to_path(
    id: &str,
    config: &crate::models::ConnConfig,
    sql: &str,
    path: &str,
    pool: &DuckPool,
    registry: &DriverRegistry,
    catalog: Option<String>,
) -> Result<u64, String> {
    validate_export_readonly_sql(config, sql)?;
    let lib_path = crate::commands::duckdb::get_duck_lib_path_pub(registry).await?;
    let conn = crate::commands::duckdb::get_or_open_pub(id, config, pool, &lib_path).await?;
    let path_esc = path.replace('\'', "''");
    let base = sql.trim().trim_end_matches(';');
    let copy_sql = format!("COPY ({base}) TO '{path_esc}' (FORMAT CSV, HEADER TRUE)");
    tokio::task::spawn_blocking(move || {
        let guard = conn.blocking_lock();
        if let Some(catalog) = catalog {
            crate::commands::duckdb::select_catalog_on_connection(&guard, &catalog)?;
        }
        crate::commands::duckdb::run_query_sync_pub(&guard, &copy_sql, 0).map(|r| r.rows_affected)
    })
    .await
    .map_err(|e| format!("线程错误: {e}"))?
}

pub(in crate::commands::db_export) struct DuckDbTempCsv {
    pub(in crate::commands::db_export) directory: std::path::PathBuf,
    pub(in crate::commands::db_export) path: std::path::PathBuf,
}

impl DuckDbTempCsv {
    pub(in crate::commands::db_export) fn new() -> Result<Self, String> {
        for _ in 0..8 {
            let directory = std::env::temp_dir().join(format!(
                "dbterm-duck-export-{}",
                uuid::Uuid::new_v4().simple()
            ));
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&directory) {
                Ok(()) => {
                    return Ok(Self {
                        path: directory.join("result.csv"),
                        directory,
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("创建 DuckDB 临时目录失败: {e}")),
            }
        }
        Err("无法分配唯一 DuckDB 临时目录".into())
    }
}

impl Drop for DuckDbTempCsv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

pub(in crate::commands::db_export) async fn export_via_temp_csv(
    id: &str,
    config: &crate::models::ConnConfig,
    sql: &str,
    pool: &DuckPool,
    registry: &DriverRegistry,
    catalog: Option<String>,
    _task_id: &str,
    ew: &mut EncodedWriter,
    fmt: &mut RowWriter<'_>,
    cancel: &Arc<AtomicBool>,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<u64, String> {
    if matches!(fmt, RowWriter::Sql { .. }) {
        return Err("此驱动尚无无损 SQL 值编码器；请使用 CSV/JSON 导出或数据库原生备份工具".into());
    }

    let temp = DuckDbTempCsv::new()?;
    let tmp = temp.path.to_string_lossy().into_owned();
    copy_to_path(id, config, sql, &tmp, pool, registry, catalog).await?;

    let file = std::fs::File::open(&tmp).map_err(|e| format!("读取 DuckDB 临时导出失败: {e}"))?;
    let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(file);
    let headers = reader
        .headers()
        .map_err(|e| format!("读取 DuckDB CSV 表头失败: {e}"))?
        .iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let mut buffer = String::with_capacity(16 * 1024);
    fmt.write_header_to(&mut buffer, &headers)?;
    ew.write_str(&buffer)
        .map_err(|e| format!("写入失败: {e}"))?;

    let mut rows = 0u64;
    for record in reader.records() {
        let record = record.map_err(|e| format!("读取 DuckDB CSV 行失败: {e}"))?;
        let values = record
            .iter()
            .map(|value| (!value.is_empty()).then(|| value.to_string()))
            .collect::<Vec<_>>();
        buffer.clear();
        fmt.write_row_to(&mut buffer, &headers, &values)?;
        ew.write_str(&buffer)
            .map_err(|e| format!("写入失败: {e}"))?;
        rows += 1;
        if rows % CANCEL_CHECK_INTERVAL == 0 && cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        if rows % PROGRESS_INTERVAL == 0 {
            let elapsed_ms = start.elapsed().as_millis() as u64;
            let _ = app.emit(
                event,
                ExportProgressEvt {
                    rows,
                    elapsed_ms,
                    rows_per_sec: if elapsed_ms > 0 {
                        rows * 1000 / elapsed_ms
                    } else {
                        0
                    },
                    file_bytes: 0,
                    done: false,
                    cancelled: false,
                    error: None,
                    phase: None,
                },
            );
        }
    }
    Ok(rows)
}

pub(in crate::commands::db_export) async fn export_xlsx_via_temp_csv(
    id: &str,
    config: &crate::models::ConnConfig,
    sql: &str,
    pool: &DuckPool,
    registry: &DriverRegistry,
    catalog: Option<String>,
    _task_id: &str,
    writer: &mut XlsxWriter,
    cancel: &Arc<AtomicBool>,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<u64, String> {
    let temp = DuckDbTempCsv::new()?;
    let tmp = temp.path.to_string_lossy().into_owned();
    copy_to_path(id, config, sql, &tmp, pool, registry, catalog).await?;

    let file = std::fs::File::open(&tmp).map_err(|e| format!("读取 DuckDB 临时导出失败: {e}"))?;
    let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(file);
    let headers = reader
        .headers()
        .map_err(|e| format!("读取 DuckDB CSV 表头失败: {e}"))?
        .iter()
        .map(|value| Some(value.to_string()))
        .collect::<Vec<_>>();
    writer.write_header(&headers)?;

    let mut rows = 0u64;
    for record in reader.records() {
        let record = record.map_err(|e| format!("读取 DuckDB CSV 行失败: {e}"))?;
        let values = record
            .iter()
            .map(|value| (!value.is_empty()).then(|| value.to_string()))
            .collect::<Vec<_>>();
        writer.write_row(&values)?;
        rows += 1;
        if rows % CANCEL_CHECK_INTERVAL == 0 && cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        if rows % PROGRESS_INTERVAL == 0 {
            let elapsed_ms = start.elapsed().as_millis() as u64;
            let _ = app.emit(
                event,
                ExportProgressEvt {
                    rows,
                    elapsed_ms,
                    rows_per_sec: if elapsed_ms > 0 {
                        rows * 1000 / elapsed_ms
                    } else {
                        0
                    },
                    file_bytes: 0,
                    done: false,
                    cancelled: false,
                    error: None,
                    phase: None,
                },
            );
        }
    }
    Ok(rows)
}
