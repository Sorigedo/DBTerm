use crate::models::ConnType;
use futures::TryStreamExt;
use std::{
    sync::{atomic::AtomicBool, Arc},
    time::Instant,
};

use super::super::{
    check_export_progress, flush_text_export_buffer, write_sql_literals, EncodedWriter, RowWriter,
    XlsxWriter, TEXT_EXPORT_FLUSH_BYTES,
};
use super::ExportStrategy;

pub(super) fn supports(conn_type: &ConnType) -> bool {
    matches!(conn_type, ConnType::Sqlite)
}

/// SQLite's decimal parser is not always correctly rounded (e.g. tiny REALs).
/// Rebuild the exact IEEE-754 value using an integer significand and powers of 2.
/// Every intermediate value is exact, so import preserves all finite f64 bits.
fn sqlite_real_literal(value: f64) -> String {
    let bits = value.to_bits();
    let fraction = bits & ((1u64 << 52) - 1);
    let encoded_exponent = ((bits >> 52) & 0x7ff) as i32;
    let (mantissa, mut exponent) = if encoded_exponent == 0 {
        (fraction, -1074)
    } else {
        (fraction | (1u64 << 52), encoded_exponent - 1023 - 52)
    };
    let sign = if bits >> 63 != 0 { "-" } else { "" };
    let mut expression = format!("CAST({sign}{mantissa} AS REAL)");
    while exponent != 0 {
        let shift = exponent.unsigned_abs().min(32);
        let factor = 1u64 << shift;
        if exponent > 0 {
            expression.push_str(&format!(" * {factor}"));
            exponent -= shift as i32;
        } else {
            expression.push_str(&format!(" / {factor}"));
            exponent += shift as i32;
        }
    }
    format!("({expression})")
}

impl ExportStrategy {
    pub(in crate::commands::db_export) fn sqlite_sql_values(
        row: &sqlx::sqlite::SqliteRow,
    ) -> Result<Vec<String>, String> {
        use sqlx::{Column, Row, TypeInfo, ValueRef};
        row.columns()
            .iter()
            .enumerate()
            .map(|(i, col)| {
                let raw = row.try_get_raw(i).map_err(|e| e.to_string())?;
                if raw.is_null() {
                    return Ok("NULL".into());
                }
                let err = |e| format!("列 {} 无法无损导出: {e}", col.name());
                match raw.type_info().name() {
                    "INTEGER" | "INT" | "BOOLEAN" => row
                        .try_get_unchecked::<i64, _>(i)
                        .map(|n| n.to_string())
                        .map_err(err),
                    "REAL" | "FLOAT" => {
                        let value: f64 = row.try_get_unchecked(i).map_err(err)?;
                        if !value.is_finite() {
                            return Err(format!(
                                "列 {} 包含非有限浮点数，暂不支持无损 SQL 导出",
                                col.name()
                            ));
                        }
                        Ok(sqlite_real_literal(value))
                    }
                    "BLOB" => row
                        .try_get_unchecked::<Vec<u8>, _>(i)
                        .map(|b| format!("X'{}'", hex::encode(b)))
                        .map_err(err),
                    "TEXT" => row
                        .try_get_unchecked::<String, _>(i)
                        .map(|text| format!("CAST(X'{}' AS TEXT)", hex::encode(text.as_bytes())))
                        .map_err(err),
                    ty => Err(format!(
                        "列 {} 的类型 {ty} 暂不支持无损 SQL 导出",
                        col.name()
                    )),
                }
            })
            .collect()
    }

    pub(in crate::commands::db_export) async fn sqlite_export_text(
        conn: &mut sqlx::sqlite::SqliteConnection,
        sql: &str,
        ew: &mut EncodedWriter,
        fmt: &mut RowWriter<'_>,
        cancel: &Arc<AtomicBool>,
        app: &tauri::AppHandle,
        event: &str,
        start: Instant,
    ) -> Result<u64, String> {
        use sqlx::{Column, Row};
        let mut stream = sqlx::query(sql).fetch(&mut *conn);
        let mut cols: Option<Vec<String>> = None;
        let mut rows = 0u64;
        let mut out = String::with_capacity(TEXT_EXPORT_FLUSH_BYTES + 64 * 1024);

        while let Some(row) = stream
            .try_next()
            .await
            .map_err(|e| format!("查询失败: {e}"))?
        {
            if cols.is_none() {
                let names: Vec<String> =
                    row.columns().iter().map(|c| c.name().to_owned()).collect();
                fmt.write_header_to(&mut out, &names)?;
                cols = Some(names);
            }
            let col_names = cols.as_ref().unwrap();
            let vals: Vec<Option<String>> = (0..col_names.len())
                .map(|i| crate::commands::query::sqlite_cell(&row, i))
                .collect();

            if matches!(fmt, RowWriter::Sql { .. }) {
                write_sql_literals(fmt, &mut out, col_names, &Self::sqlite_sql_values(&row)?)?;
            } else {
                fmt.write_row_to(&mut out, col_names, &vals)?;
            }
            rows += 1;

            if out.len() >= TEXT_EXPORT_FLUSH_BYTES {
                flush_text_export_buffer(ew, &mut out)?;
            }
            check_export_progress(rows, cancel, app, event, start)?;
        }
        flush_text_export_buffer(ew, &mut out)?;
        Ok(rows)
    }

    pub(in crate::commands::db_export) async fn sqlite_export_xlsx(
        conn: &mut sqlx::sqlite::SqliteConnection,
        sql: &str,
        xw: &mut XlsxWriter,
        cancel: &Arc<AtomicBool>,
        app: &tauri::AppHandle,
        event: &str,
        start: Instant,
    ) -> Result<u64, String> {
        use sqlx::{Column, Row};
        let mut stream = sqlx::query(sql).fetch(&mut *conn);
        let mut cols: Option<Vec<String>> = None;
        let mut rows = 0u64;

        while let Some(row) = stream
            .try_next()
            .await
            .map_err(|e| format!("查询失败: {e}"))?
        {
            if cols.is_none() {
                let names: Vec<String> =
                    row.columns().iter().map(|c| c.name().to_owned()).collect();
                xw.write_header(&names.iter().map(|s| Some(s.clone())).collect::<Vec<_>>())?;
                cols = Some(names);
            }
            let col_names = cols.as_ref().unwrap();
            let vals: Vec<Option<String>> = (0..col_names.len())
                .map(|i| crate::commands::query::sqlite_cell(&row, i))
                .collect();
            xw.write_row(&vals)?;
            rows += 1;

            check_export_progress(rows, cancel, app, event, start)?;
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::ExportStrategy;

    #[tokio::test]
    async fn sqlite_sql_export_round_trips_storage_classes_and_bytes() {
        use sqlx::{Connection, Row};
        let mut conn = sqlx::sqlite::SqliteConnection::connect(":memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE src(id INTEGER, value)")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE dst(id INTEGER, value)")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO src VALUES (1,X'00ff415c27'),(2,'0xABCD'),(3,CAST(X'00615c27e4b8ad' AS TEXT)),(4,NULL),(5,9223372036854775807),(6,-9223372036854775808),(7,1.0),(8,1e-300),(9,-0.0),(10,X''),(11,'')")
            .execute(&mut conn).await.unwrap();
        let rows = sqlx::query("SELECT id,value FROM src ORDER BY id")
            .fetch_all(&mut conn)
            .await
            .unwrap();
        for row in &rows {
            let values = ExportStrategy::sqlite_sql_values(row).unwrap();
            sqlx::query(&format!(
                "INSERT INTO dst(id,value) VALUES ({})",
                values.join(",")
            ))
            .execute(&mut conn)
            .await
            .unwrap();
        }
        let signature = |table: &str| {
            format!("SELECT id,typeof(value),hex(value),quote(value) FROM {table} ORDER BY id")
        };
        let mut signatures = Vec::new();
        for table in ["src", "dst"] {
            let rows = sqlx::query(&signature(table))
                .fetch_all(&mut conn)
                .await
                .unwrap();
            signatures.push(
                rows.iter()
                    .map(|row| {
                        (
                            row.get::<i64, _>(0),
                            row.get::<String, _>(1),
                            row.get::<String, _>(2),
                            row.get::<String, _>(3),
                        )
                    })
                    .collect::<Vec<_>>(),
            );
        }
        let real_source: f64 = sqlx::query_scalar("SELECT value FROM src WHERE id=8")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let real_target: f64 = sqlx::query_scalar("SELECT value FROM dst WHERE id=8")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(real_source.to_bits(), real_target.to_bits());
        assert_eq!(signatures[0], signatures[1]);
        let infinity = sqlx::query("SELECT 1e999 AS infinity")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert!(ExportStrategy::sqlite_sql_values(&infinity).is_err());
    }
}
