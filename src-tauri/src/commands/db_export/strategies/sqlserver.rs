use crate::models::ConnType;
use futures::TryStreamExt;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};
use tauri::Emitter;

use super::super::{
    validate_export_readonly_sql, write_sql_literals, EncodedWriter, ExportProgressEvt, RowWriter,
    SsPool, XlsxWriter, CANCEL_CHECK_INTERVAL, PROGRESS_INTERVAL,
};

#[cfg(test)]
mod codec_tests {
    use super::sqlserver_text_literal;

    #[test]
    fn unicode_literal_preserves_utf16_nul_quotes_and_astral_text() {
        assert_eq!(sqlserver_text_literal(""), "CONVERT(nvarchar(max),0x)");
        assert_eq!(
            sqlserver_text_literal("0xABCD"),
            "CONVERT(nvarchar(max),0x300078004100420043004400)"
        );
        assert_eq!(
            sqlserver_text_literal("中\0'\\😀"),
            "CONVERT(nvarchar(max),0x2d4e000027005c003dd800de)"
        );
    }
}

fn sqlserver_text_literal(text: &str) -> String {
    let bytes = text
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    format!("CONVERT(nvarchar(max),0x{})", hex::encode(bytes))
}

pub(in crate::commands::db_export) fn sqlserver_sql_values(
    row: &tiberius::Row,
) -> Result<Vec<String>, String> {
    use tiberius::ColumnData as D;
    row.cells()
        .enumerate()
        .map(|(i, (column, value))| {
            macro_rules! scalar {
                ($v:expr) => {
                    Ok($v
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_else(|| "NULL".into()))
                };
            }
            macro_rules! temporal {
                ($v:expr, $ty:ty, $sql_ty:expr) => {{
                    if $v.is_none() {
                        return Ok("NULL".into());
                    }
                    let value = row
                        .try_get::<$ty, _>(i)
                        .map_err(|e| format!("列 {} 无法无损导出: {e}", column.name()))?
                        .ok_or_else(|| format!("列 {} 解码丢失了非空值", column.name()))?;
                    Ok(format!(
                        "CONVERT({}, '{}', 127)",
                        $sql_ty,
                        value.to_string().replacen(' ', "T", 1).replace(' ', "")
                    ))
                }};
            }
            if matches!(
                column.column_type(),
                tiberius::ColumnType::Money | tiberius::ColumnType::Money4
            ) {
                return Err(format!(
                    "列 {} 的 MONEY 值已被驱动转换为浮点数，暂不支持无损 SQL 导出",
                    column.name()
                ));
            }
            match value {
                D::U8(v) => scalar!(v),
                D::I16(v) => scalar!(v),
                D::I32(v) => scalar!(v),
                D::I64(v) => scalar!(v),
                D::F32(v) => {
                    if v.is_some_and(|x| !x.is_finite()) {
                        return Err("非有限浮点数无法无损导出".into());
                    }
                    scalar!(v)
                }
                D::F64(v) => {
                    if v.is_some_and(|x| !x.is_finite()) {
                        return Err("非有限浮点数无法无损导出".into());
                    }
                    scalar!(v)
                }
                D::Bit(v) => Ok(v
                    .map(|x| if x { "1" } else { "0" })
                    .unwrap_or("NULL")
                    .into()),
                D::String(v) => Ok(v
                    .as_ref()
                    .map(|x| sqlserver_text_literal(x))
                    .unwrap_or_else(|| "NULL".into())),
                D::Binary(v) => Ok(v
                    .as_ref()
                    .map(|x| format!("0x{}", hex::encode(x)))
                    .unwrap_or_else(|| "NULL".into())),
                D::Guid(v) => Ok(v
                    .as_ref()
                    .map(|x| format!("'{x}'"))
                    .unwrap_or_else(|| "NULL".into())),
                D::Numeric(v) => v
                    .as_ref()
                    .map(|n| {
                        super::super::scaled_decimal(&n.value().to_string(), n.scale() as usize)
                    })
                    .unwrap_or_else(|| Ok("NULL".into())),
                D::Xml(v) => Ok(v
                    .as_ref()
                    .map(|x| sqlserver_text_literal(&x.to_string()))
                    .unwrap_or_else(|| "NULL".into())),
                D::DateTime(v) => temporal!(v, chrono::NaiveDateTime, "datetime"),
                D::SmallDateTime(v) => temporal!(v, chrono::NaiveDateTime, "smalldatetime"),
                D::Date(v) => temporal!(v, chrono::NaiveDate, "date"),
                D::Time(v) => temporal!(v, chrono::NaiveTime, "time(7)"),
                D::DateTime2(v) => temporal!(v, chrono::NaiveDateTime, "datetime2(7)"),
                D::DateTimeOffset(v) => {
                    temporal!(
                        v,
                        chrono::DateTime<chrono::FixedOffset>,
                        "datetimeoffset(7)"
                    )
                }
            }
        })
        .collect()
}

pub(super) fn supports(conn_type: &ConnType) -> bool {
    matches!(conn_type, ConnType::SqlServer)
}

pub(super) fn quote_identifier(identifier: &str) -> String {
    format!("[{}]", identifier.replace(']', "]]"))
}

pub(in crate::commands::db_export) async fn export_text(
    id: &str,
    config: &crate::models::ConnConfig,
    sql: &str,
    ss_pool: &SsPool,
    writer: &mut EncodedWriter,
    format: &mut RowWriter<'_>,
    cancel: &Arc<AtomicBool>,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<u64, String> {
    validate_export_readonly_sql(config, sql)?;
    use tiberius::QueryItem;
    let entry = crate::commands::sqlserver::get_entry(
        id,
        ss_pool,
        config,
        crate::keychain::get_password(id)?.as_deref(),
    )
    .await?;
    let mut entry = entry.lock().await;
    let mut stream = entry
        .client
        .simple_query(sql)
        .await
        .map_err(|e| format!("SQL Server 查询失败: {e}"))?;

    let mut columns: Option<Vec<String>> = None;
    let mut rows = 0u64;
    let mut identity_guard_written = false;
    let mut buffer = String::with_capacity(8 * 1024);

    while let Some(item) = stream
        .try_next()
        .await
        .map_err(|e| format!("SQL Server 读取失败: {e}"))?
    {
        match item {
            QueryItem::Metadata(metadata) => {
                if columns.is_none() {
                    let names = metadata
                        .columns()
                        .iter()
                        .map(|column| column.name().to_string())
                        .collect::<Vec<_>>();
                    buffer.clear();
                    format.write_header_to(&mut buffer, &names)?;
                    writer
                        .write_str(&buffer)
                        .map_err(|e| format!("写入失败: {e}"))?;
                    columns = Some(names);
                }
            }
            QueryItem::Row(row) => {
                if columns.is_none() {
                    let names = row
                        .columns()
                        .iter()
                        .map(|column| column.name().to_string())
                        .collect::<Vec<_>>();
                    buffer.clear();
                    format.write_header_to(&mut buffer, &names)?;
                    writer
                        .write_str(&buffer)
                        .map_err(|e| format!("写入失败: {e}"))?;
                    columns = Some(names);
                }
                let column_names = columns.as_ref().unwrap();
                let values = if matches!(format, RowWriter::Sql { .. }) {
                    Vec::new()
                } else {
                    (0..column_names.len())
                        .map(|index| crate::commands::sqlserver::cell_to_string(&row, index))
                        .collect()
                };
                buffer.clear();
                if let RowWriter::Sql { table, quote, .. } = format {
                    if !identity_guard_written {
                        let target = quote.quote(table);
                        let name_literals = column_names
                            .iter()
                            .map(|name| sqlserver_text_literal(name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        buffer.push_str(&format!(
                            "DECLARE @DBTERM_HAS_IDENTITY bit = CASE WHEN EXISTS (SELECT 1 FROM sys.identity_columns WHERE object_id=OBJECT_ID({}) AND name IN ({name_literals})) THEN 1 ELSE 0 END;\nIF @DBTERM_HAS_IDENTITY=1 SET IDENTITY_INSERT {target} ON;\n",
                            sqlserver_text_literal(&target)
                        ));
                        identity_guard_written = true;
                    }
                    write_sql_literals(
                        format,
                        &mut buffer,
                        column_names,
                        &sqlserver_sql_values(&row)?,
                    )?;
                } else {
                    format.write_row_to(&mut buffer, column_names, &values)?;
                }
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
            }
        }
    }
    if identity_guard_written {
        if let RowWriter::Sql { table, quote, .. } = format {
            writer
                .write_str(&format!(
                    "IF @DBTERM_HAS_IDENTITY=1 SET IDENTITY_INSERT {} OFF;\n",
                    quote.quote(table)
                ))
                .map_err(|e| format!("写入失败: {e}"))?;
        }
    }
    Ok(rows)
}

pub(in crate::commands::db_export) async fn export_xlsx(
    id: &str,
    config: &crate::models::ConnConfig,
    sql: &str,
    ss_pool: &SsPool,
    writer: &mut XlsxWriter,
    cancel: &Arc<AtomicBool>,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<u64, String> {
    validate_export_readonly_sql(config, sql)?;
    use tiberius::QueryItem;
    let entry = crate::commands::sqlserver::get_entry(
        id,
        ss_pool,
        config,
        crate::keychain::get_password(id)?.as_deref(),
    )
    .await?;
    let mut entry = entry.lock().await;
    let mut stream = entry
        .client
        .simple_query(sql)
        .await
        .map_err(|e| format!("SQL Server 查询失败: {e}"))?;

    let mut columns: Option<Vec<String>> = None;
    let mut rows = 0u64;
    while let Some(item) = stream
        .try_next()
        .await
        .map_err(|e| format!("SQL Server 读取失败: {e}"))?
    {
        match item {
            QueryItem::Metadata(metadata) => {
                if columns.is_none() {
                    let names = metadata
                        .columns()
                        .iter()
                        .map(|column| column.name().to_string())
                        .collect::<Vec<_>>();
                    writer.write_header(
                        &names
                            .iter()
                            .map(|name| Some(name.clone()))
                            .collect::<Vec<_>>(),
                    )?;
                    columns = Some(names);
                }
            }
            QueryItem::Row(row) => {
                if columns.is_none() {
                    let names = row
                        .columns()
                        .iter()
                        .map(|column| column.name().to_string())
                        .collect::<Vec<_>>();
                    writer.write_header(
                        &names
                            .iter()
                            .map(|name| Some(name.clone()))
                            .collect::<Vec<_>>(),
                    )?;
                    columns = Some(names);
                }
                let column_names = columns.as_ref().unwrap();
                let values = (0..column_names.len())
                    .map(|index| crate::commands::sqlserver::cell_to_string(&row, index))
                    .collect::<Vec<_>>();
                writer.write_row(&values)?;
                rows += 1;
                if rows % CANCEL_CHECK_INTERVAL == 0 && cancel.load(Ordering::Relaxed) {
                    return Err("已取消".into());
                }
                if rows % PROGRESS_INTERVAL == 0 {
                    emit_progress(app, event, rows, start);
                }
            }
        }
    }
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
