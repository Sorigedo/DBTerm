use crate::models::ConnType;
use futures::StreamExt;
use std::io::Write;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};
use tauri::Emitter;

use super::super::{
    validate_export_readonly_sql, write_sql_literals, Enc, EncodedWriter, ExportLineBuffer,
    ExportProgressEvt, RowWriter, XlsxWriter, CANCEL_CHECK_INTERVAL, PROGRESS_INTERVAL,
};

#[cfg(test)]
mod codec_tests {
    use super::clickhouse_sql_value;

    #[test]
    fn sql_literals_preserve_bytes_small_decimals_and_nested_values() {
        use klickhouse::Value as V;
        assert_eq!(
            clickhouse_sql_value(&V::String(vec![0, 255, 39, 92])).unwrap(),
            "unhex('00ff275c')"
        );
        assert_eq!(
            clickhouse_sql_value(&V::String(Vec::new())).unwrap(),
            "unhex('')"
        );
        assert_eq!(
            clickhouse_sql_value(&V::Decimal64(6, 123)).unwrap(),
            "toDecimal64('0.000123', 6)"
        );
        assert_eq!(
            clickhouse_sql_value(&V::Decimal32(2, -5)).unwrap(),
            "toDecimal32('-0.05', 2)"
        );
        assert_eq!(
            clickhouse_sql_value(&V::Decimal128(0, i128::MIN)).unwrap(),
            format!("toDecimal128('{}', 0)", i128::MIN)
        );
        assert_eq!(
            clickhouse_sql_value(&V::UInt64(u64::MAX)).unwrap(),
            u64::MAX.to_string()
        );
        let nested = V::Map(
            vec![V::String(b"a".to_vec())],
            vec![V::Tuple(vec![
                V::Null,
                V::Array(vec![V::String(b"0xABCD".to_vec())]),
            ])],
        );
        assert_eq!(
            clickhouse_sql_value(&nested).unwrap(),
            "map(unhex('61'), tuple(NULL, [unhex('307841424344')]))"
        );
        assert!(super::super::super::scaled_decimal("1", 77).is_err());
    }
}

fn clickhouse_sql_value(value: &klickhouse::Value) -> Result<String, String> {
    use klickhouse::Value as V;
    macro_rules! decimal {
        ($n:expr, $scale:expr, $bits:expr) => {
            Ok(format!(
                "toDecimal{}('{}', {})",
                $bits,
                super::super::scaled_decimal(&$n.to_string(), *$scale)?,
                $scale
            ))
        };
    }
    match value {
        V::Null => Ok("NULL".into()),
        V::String(bytes) => Ok(format!("unhex('{}')", hex::encode(bytes))),
        V::Int8(v) => Ok(v.to_string()),
        V::Int16(v) => Ok(v.to_string()),
        V::Int32(v) => Ok(v.to_string()),
        V::Int64(v) => Ok(v.to_string()),
        V::UInt8(v) => Ok(v.to_string()),
        V::UInt16(v) => Ok(v.to_string()),
        V::UInt32(v) => Ok(v.to_string()),
        V::UInt64(v) => Ok(v.to_string()),
        V::Int128(v) => Ok(format!("toInt128('{v}')")),
        V::Int256(v) => Ok(format!("toInt256('{v}')")),
        V::UInt128(v) => Ok(format!("toUInt128('{v}')")),
        V::UInt256(v) => Ok(format!("toUInt256('{v}')")),
        V::Float32(v) => Ok(format!("toFloat32('{v}')")),
        V::Float64(v) => Ok(format!("toFloat64('{v}')")),
        V::Decimal32(scale, n) => decimal!(n, scale, 32),
        V::Decimal64(scale, n) => decimal!(n, scale, 64),
        V::Decimal128(scale, n) => decimal!(n, scale, 128),
        V::Decimal256(scale, n) => decimal!(n, scale, 256),
        V::Uuid(v) => Ok(format!("toUUID('{v}')")),
        V::Enum8(v) => Ok(v.to_string()),
        V::Enum16(v) => Ok(v.to_string()),
        V::Date(v) => Ok(format!("toDate({})", v.0)),
        V::DateTime(v) => Ok(format!("toDateTime({}, '{}')", v.1, v.0)),
        V::DateTime64(v) => {
            if v.2 > 9 {
                return Err("DateTime64 精度不受支持".into());
            }
            let nanos = i64::try_from((v.1 as i64 as i128) * 10i128.pow(9 - v.2 as u32))
                .map_err(|_| "DateTime64 超出无损纳秒导出范围".to_string())?;
            Ok(format!(
                "fromUnixTimestamp64Nano(toInt64('{nanos}'), '{}')",
                v.0
            ))
        }
        V::Array(values) => Ok(format!(
            "[{}]",
            values
                .iter()
                .map(clickhouse_sql_value)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ")
        )),
        V::Tuple(values) => Ok(format!(
            "tuple({})",
            values
                .iter()
                .map(clickhouse_sql_value)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ")
        )),
        V::Map(keys, values) => {
            if keys.len() != values.len() {
                return Err("Map 键值数量不一致".into());
            }
            let pairs = keys
                .iter()
                .zip(values)
                .map(|(key, value)| {
                    Ok(format!(
                        "{}, {}",
                        clickhouse_sql_value(key)?,
                        clickhouse_sql_value(value)?
                    ))
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(format!("map({})", pairs.join(", ")))
        }
        V::Ipv4(v) => Ok(format!("toIPv4('{v}')")),
        V::Ipv6(v) => Ok(format!("toIPv6('{v}')")),
        V::Point(_) | V::Ring(_) | V::Polygon(_) | V::MultiPolygon(_) => {
            Err("地理类型暂不支持无损 SQL 导出".into())
        }
    }
}

pub(super) fn supports(conn_type: &ConnType) -> bool {
    matches!(conn_type, ConnType::ClickHouse)
}

pub(super) fn quote_identifier(identifier: &str) -> String {
    super::quote_backtick_identifier(identifier)
}

pub(in crate::commands::db_export) async fn export_text_tcp(
    config: &crate::models::ConnConfig,
    sql: &str,
    writer: &mut EncodedWriter,
    format: &mut RowWriter<'_>,
    cancel: &Arc<AtomicBool>,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<u64, String> {
    validate_export_readonly_sql(config, sql)?;
    let client = crate::commands::clickhouse_tcp::connect(
        config,
        crate::keychain::get_password(&config.id)?.as_deref(),
    )
    .await?;
    let mut stream = client
        .query_raw(sql)
        .await
        .map_err(|e| format!("ClickHouse 查询失败: {e}"))?;
    let mut columns: Option<Vec<String>> = None;
    let mut rows = 0u64;
    let mut buffer = String::with_capacity(16 * 1024);

    while let Some(block) = stream.next().await {
        let block = block.map_err(|e| format!("ClickHouse 读取数据块失败: {e}"))?;
        if columns.is_none() && !block.column_types.is_empty() {
            let names = block.column_types.keys().cloned().collect::<Vec<_>>();
            buffer.clear();
            format.write_header_to(&mut buffer, &names)?;
            writer
                .write_str(&buffer)
                .map_err(|e| format!("写入失败: {e}"))?;
            columns = Some(names);
        }
        let Some(column_names) = columns.as_ref() else {
            continue;
        };
        for row_index in 0..block.rows as usize {
            let values = column_names
                .iter()
                .map(|column| {
                    block
                        .column_data
                        .get(column)
                        .and_then(|values| values.get(row_index))
                        .and_then(crate::commands::clickhouse_tcp::value_to_string)
                })
                .collect::<Vec<_>>();
            buffer.clear();
            if matches!(format, RowWriter::Sql { .. }) {
                let sql_values = column_names
                    .iter()
                    .map(|column| {
                        let value = block
                            .column_data
                            .get(column)
                            .and_then(|values| values.get(row_index))
                            .ok_or_else(|| format!("列 {column} 缺少数据"))?;
                        clickhouse_sql_value(value)
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                write_sql_literals(format, &mut buffer, column_names, &sql_values)?;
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
    Ok(rows)
}

pub(in crate::commands::db_export) async fn export_xlsx_tcp(
    config: &crate::models::ConnConfig,
    sql: &str,
    writer: &mut XlsxWriter,
    cancel: &Arc<AtomicBool>,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<u64, String> {
    validate_export_readonly_sql(config, sql)?;
    let client = crate::commands::clickhouse_tcp::connect(
        config,
        crate::keychain::get_password(&config.id)?.as_deref(),
    )
    .await?;
    let mut stream = client
        .query_raw(sql)
        .await
        .map_err(|e| format!("ClickHouse 查询失败: {e}"))?;
    let mut columns: Option<Vec<String>> = None;
    let mut rows = 0u64;

    while let Some(block) = stream.next().await {
        let block = block.map_err(|e| format!("ClickHouse 读取数据块失败: {e}"))?;
        if columns.is_none() && !block.column_types.is_empty() {
            let names = block.column_types.keys().cloned().collect::<Vec<_>>();
            writer.write_header(
                &names
                    .iter()
                    .map(|name| Some(name.clone()))
                    .collect::<Vec<_>>(),
            )?;
            columns = Some(names);
        }
        let Some(column_names) = columns.as_ref() else {
            continue;
        };
        for row_index in 0..block.rows as usize {
            let values = column_names
                .iter()
                .map(|column| {
                    block
                        .column_data
                        .get(column)
                        .and_then(|values| values.get(row_index))
                        .and_then(crate::commands::clickhouse_tcp::value_to_string)
                })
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
    Ok(rows)
}

fn json_value_to_string(value: &serde_json::Value) -> Option<String> {
    if value.is_null() {
        None
    } else if let Some(value) = value.as_str() {
        Some(value.to_string())
    } else {
        Some(value.to_string())
    }
}

async fn http_request(
    config: &crate::models::ConnConfig,
    sql: &str,
) -> Result<
    (
        reqwest::RequestBuilder,
        Option<Arc<crate::db_tunnel::DbTunnel>>,
    ),
    String,
> {
    let password = crate::keychain::get_password(&config.id)?;
    let port = config.port.unwrap_or(8123);
    let tunnel = crate::commands::clickhouse::open_tunnel(config, port).await?;
    let (host, port) = if let Some(tunnel) = tunnel.as_ref() {
        if config.use_ssl {
            (config.host.as_deref().unwrap_or("127.0.0.1"), port)
        } else {
            ("127.0.0.1", tunnel.local_port)
        }
    } else {
        (config.host.as_deref().unwrap_or("127.0.0.1"), port)
    };
    let client = crate::commands::clickhouse::client_for_tunnel(
        config,
        tunnel
            .as_ref()
            .filter(|_| config.use_ssl)
            .map(|tunnel| tunnel.local_port),
    )?;
    let mut request = client
        .post(crate::commands::clickhouse::base_url_at(config, host, port))
        .header(
            "X-ClickHouse-User",
            config.username.as_deref().unwrap_or("default"),
        );
    if let Some(password) = password.as_deref().filter(|password| !password.is_empty()) {
        request = request.header("X-ClickHouse-Key", password);
    }
    if let Some(database) = config
        .database
        .as_deref()
        .filter(|database| !database.is_empty())
    {
        request = request.query(&[("database", database)]);
    }
    Ok((request.body(sql.to_string()), tunnel))
}

async fn export_http_rows(
    config: &crate::models::ConnConfig,
    sql: &str,
    mut on_item: impl FnMut(&[String], Option<&[Option<String>]>) -> Result<(), String>,
    cancel: &Arc<AtomicBool>,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<u64, String> {
    validate_export_readonly_sql(config, sql)?;
    let base = sql.trim().trim_end_matches(';');
    let stream_sql = format!("SELECT * FROM ({base}) FORMAT JSONCompactEachRowWithNamesAndTypes");
    let (request, _tunnel) = http_request(config, &stream_sql).await?;
    let response = request
        .send()
        .await
        .map_err(|e| format!("ClickHouse 请求失败: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(format!(
            "ClickHouse 错误（HTTP {}）：{}",
            status.as_u16(),
            text.trim()
        ));
    }

    let mut stream = response.bytes_stream();
    let mut pending = ExportLineBuffer::default();
    let mut line_no = 0u64;
    let mut rows = 0u64;
    let mut columns = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("ClickHouse 读取响应失败: {e}"))?;
        pending.push(&chunk);
        while let Some(line) = pending.next_line() {
            let line = String::from_utf8_lossy(line).trim().to_string();
            if line.is_empty() {
                continue;
            }
            line_no += 1;
            let values: Vec<serde_json::Value> = serde_json::from_str(&line)
                .map_err(|e| format!("解析 ClickHouse 流式行失败: {e}"))?;
            if line_no == 1 {
                columns = values
                    .iter()
                    .map(|value| value.as_str().unwrap_or("").to_string())
                    .collect();
                on_item(&columns, None)?;
            } else if line_no == 2 {
                continue;
            } else {
                let row = values.iter().map(json_value_to_string).collect::<Vec<_>>();
                on_item(&columns, Some(&row))?;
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
    if !pending.remainder().is_empty() {
        let line = String::from_utf8_lossy(pending.remainder())
            .trim()
            .to_string();
        if !line.is_empty() {
            line_no += 1;
            let values: Vec<serde_json::Value> = serde_json::from_str(&line)
                .map_err(|e| format!("解析 ClickHouse 流式行失败: {e}"))?;
            if line_no == 1 {
                columns = values
                    .iter()
                    .map(|value| value.as_str().unwrap_or("").to_string())
                    .collect();
                on_item(&columns, None)?;
            } else if line_no > 2 {
                let row = values.iter().map(json_value_to_string).collect::<Vec<_>>();
                on_item(&columns, Some(&row))?;
                rows += 1;
            }
        }
    }
    Ok(rows)
}

pub(in crate::commands::db_export) async fn export_text_http(
    config: &crate::models::ConnConfig,
    sql: &str,
    writer: &mut EncodedWriter,
    format: &mut RowWriter<'_>,
    cancel: &Arc<AtomicBool>,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<u64, String> {
    if let RowWriter::Sql { table, .. } = format {
        if matches!(writer.encoding, Enc::Gbk) {
            return Err("ClickHouse 原生 SQL 导出仅支持 UTF-8，请更改编码".into());
        }
        let base = sql.trim().trim_end_matches(';');
        let query = format!("SELECT * FROM ({base}) FORMAT SQLInsert");
        let (request, _tunnel) = http_request(config, &query).await?;
        let response = request
            .query(&[
                ("output_format_sql_insert_table_name", *table),
                ("output_format_sql_insert_include_column_names", "1"),
                ("output_format_sql_insert_quote_names", "1"),
                ("output_format_sql_insert_max_batch_size", "1"),
            ])
            .send()
            .await
            .map_err(|e| format!("ClickHouse SQL 导出失败: {e}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "ClickHouse SQL 导出失败: {}",
                response.text().await.unwrap_or_default()
            ));
        }
        let mut bytes = response.bytes_stream();
        let mut rows = 0;
        while let Some(chunk) = bytes.next().await {
            if cancel.load(Ordering::Relaxed) {
                return Err("已取消".into());
            }
            let chunk = chunk.map_err(|e| format!("ClickHouse SQL 导出读取失败: {e}"))?;
            rows += chunk.iter().filter(|byte| **byte == b'\n').count() as u64;
            writer
                .inner
                .write_all(&chunk)
                .map_err(|e| format!("写入失败: {e}"))?;
        }
        return Ok(rows);
    }

    let mut buffer = String::with_capacity(16 * 1024);
    export_http_rows(
        config,
        sql,
        |columns, values| {
            buffer.clear();
            if let Some(values) = values {
                format.write_row_to(&mut buffer, columns, values)?;
            } else {
                format.write_header_to(&mut buffer, columns)?;
            }
            writer
                .write_str(&buffer)
                .map_err(|e| format!("写入失败: {e}"))
        },
        cancel,
        app,
        event,
        start,
    )
    .await
}

pub(in crate::commands::db_export) async fn export_xlsx_http(
    config: &crate::models::ConnConfig,
    sql: &str,
    writer: &mut XlsxWriter,
    cancel: &Arc<AtomicBool>,
    app: &tauri::AppHandle,
    event: &str,
    start: Instant,
) -> Result<u64, String> {
    export_http_rows(
        config,
        sql,
        |columns, values| {
            if let Some(values) = values {
                writer.write_row(values)
            } else {
                writer.write_header(
                    &columns
                        .iter()
                        .map(|name| Some(name.clone()))
                        .collect::<Vec<_>>(),
                )
            }
        },
        cancel,
        app,
        event,
        start,
    )
    .await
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
