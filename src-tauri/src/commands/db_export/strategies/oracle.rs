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
    validate_export_readonly_sql, DriverRegistry, EncodedWriter, ExportProgressEvt, RowWriter,
    XlsxWriter, CANCEL_CHECK_INTERVAL, PROGRESS_INTERVAL,
};

pub(super) fn supports(conn_type: &ConnType) -> bool {
    matches!(conn_type, ConnType::Oracle)
}

pub(in crate::commands::db_export) async fn export_text(
    config: crate::models::ConnConfig,
    sql: &str,
    registry: &DriverRegistry,
    schema: Option<String>,
    writer: &mut EncodedWriter,
    format: &mut RowWriter<'_>,
    cancel: &Arc<AtomicBool>,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<u64, String> {
    validate_export_readonly_sql(&config, sql)?;
    if matches!(format, RowWriter::Sql { .. }) {
        return Err("此驱动尚无无损 SQL 值编码器；请使用 CSV/JSON 导出或数据库原生备份工具".into());
    }

    let password = crate::keychain::get_password(&config.id)?;
    let mut buffer = String::with_capacity(16 * 1024);
    let mut rows = 0u64;
    crate::commands::oracle::stream_query_rows_in_schema(
        config,
        sql.to_string(),
        password,
        registry,
        schema,
        |columns, values| {
            buffer.clear();
            if let Some(values) = values {
                format.write_row_to(&mut buffer, columns, values)?;
                writer
                    .write_str(&buffer)
                    .map_err(|e| format!("写入失败: {e}"))?;
                rows += 1;
                if rows % CANCEL_CHECK_INTERVAL == 0 && cancel.load(Ordering::Relaxed) {
                    return Err("已取消".into());
                }
                if rows % PROGRESS_INTERVAL == 0 {
                    emit_progress(app, event, rows, start);
                }
            } else {
                format.write_header_to(&mut buffer, columns)?;
                writer
                    .write_str(&buffer)
                    .map_err(|e| format!("写入失败: {e}"))?;
            }
            Ok(())
        },
    )
    .await?;
    Ok(rows)
}

pub(in crate::commands::db_export) async fn export_xlsx(
    config: crate::models::ConnConfig,
    sql: &str,
    registry: &DriverRegistry,
    schema: Option<String>,
    writer: &mut XlsxWriter,
    cancel: &Arc<AtomicBool>,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<u64, String> {
    validate_export_readonly_sql(&config, sql)?;
    let password = crate::keychain::get_password(&config.id)?;
    let mut rows = 0u64;
    crate::commands::oracle::stream_query_rows_in_schema(
        config,
        sql.to_string(),
        password,
        registry,
        schema,
        |columns, values| {
            if let Some(values) = values {
                writer.write_row(values)?;
                rows += 1;
                if rows % CANCEL_CHECK_INTERVAL == 0 && cancel.load(Ordering::Relaxed) {
                    return Err("已取消".into());
                }
                if rows % PROGRESS_INTERVAL == 0 {
                    emit_progress(app, event, rows, start);
                }
            } else {
                writer.write_header(
                    &columns
                        .iter()
                        .map(|value| Some(value.clone()))
                        .collect::<Vec<_>>(),
                )?;
            }
            Ok(())
        },
    )
    .await?;
    Ok(rows)
}

fn emit_progress(app: &tauri::AppHandle, event: &str, rows: u64, start: Instant) {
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
