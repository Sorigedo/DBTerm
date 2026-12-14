use crate::models::ConnType;
use futures::TryStreamExt;
use std::{
    sync::{atomic::AtomicBool, Arc},
    time::Instant,
};

use super::super::{
    check_export_progress, flush_text_export_buffer, is_xlsx_number_literal, write_sql_literals,
    EncodedWriter, RowWriter, XlsxCell, XlsxWriter, TEXT_EXPORT_FLUSH_BYTES,
};
use super::ExportStrategy;

pub(super) fn supports(conn_type: &ConnType) -> bool {
    matches!(
        conn_type,
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss
    )
}

#[derive(Clone, Copy)]
enum PgExportCellKind {
    Bool,
    I16,
    I32,
    I64,
    F32,
    F64,
    Date,
    DateTime,
    Time,
    DateTimeTz,
    Text,
    Bytes,
    Unknown,
}

fn pg_export_cell_kinds(columns: &[sqlx::postgres::PgColumn]) -> Vec<PgExportCellKind> {
    use sqlx::{Column, TypeInfo};
    columns
        .iter()
        .map(
            |col| match col.type_info().name().to_ascii_uppercase().as_str() {
                "BOOL" | "BOOLEAN" => PgExportCellKind::Bool,
                "INT2" | "SMALLINT" => PgExportCellKind::I16,
                "INT4" | "INTEGER" => PgExportCellKind::I32,
                "INT8" | "BIGINT" => PgExportCellKind::I64,
                "FLOAT4" | "REAL" => PgExportCellKind::F32,
                "FLOAT8" | "DOUBLE PRECISION" => PgExportCellKind::F64,
                "DATE" => PgExportCellKind::Date,
                "TIMESTAMP" => PgExportCellKind::DateTime,
                "TIME" => PgExportCellKind::Time,
                "TIMESTAMPTZ" => PgExportCellKind::DateTimeTz,
                "TEXT" | "VARCHAR" | "CHAR" | "BPCHAR" | "NAME" | "NUMERIC" | "DECIMAL"
                | "JSON" | "JSONB" | "UUID" | "INET" | "CIDR" | "MACADDR" => PgExportCellKind::Text,
                "BYTEA" => PgExportCellKind::Bytes,
                _ => PgExportCellKind::Unknown,
            },
        )
        .collect()
}

fn pg_export_cell(row: &sqlx::postgres::PgRow, i: usize, kind: PgExportCellKind) -> Option<String> {
    use sqlx::Row;
    match kind {
        PgExportCellKind::Bool => row
            .try_get::<Option<bool>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        PgExportCellKind::I16 => row
            .try_get::<Option<i16>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        PgExportCellKind::I32 => row
            .try_get::<Option<i32>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        PgExportCellKind::I64 => row
            .try_get::<Option<i64>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        PgExportCellKind::F32 => row
            .try_get::<Option<f32>, _>(i)
            .ok()
            .flatten()
            .map(crate::commands::db_extra::fmt_f32),
        PgExportCellKind::F64 => row
            .try_get::<Option<f64>, _>(i)
            .ok()
            .flatten()
            .map(crate::commands::db_extra::fmt_f64),
        PgExportCellKind::Date => row
            .try_get::<Option<chrono::NaiveDate>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        PgExportCellKind::DateTime => row
            .try_get::<Option<chrono::NaiveDateTime>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        PgExportCellKind::Time => row
            .try_get::<Option<chrono::NaiveTime>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        PgExportCellKind::DateTimeTz => row
            .try_get::<Option<chrono::DateTime<chrono::Utc>>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        PgExportCellKind::Text => row.try_get::<Option<String>, _>(i).ok().flatten(),
        PgExportCellKind::Bytes => row
            .try_get::<Option<Vec<u8>>, _>(i)
            .ok()
            .flatten()
            .map(|b| format!("0x{}", hex::encode(b))),
        PgExportCellKind::Unknown => crate::commands::query::pg_cell(row, i),
    }
}

fn pg_xlsx_cell(row: &sqlx::postgres::PgRow, i: usize, kind: PgExportCellKind) -> Option<XlsxCell<'static>> {
    let is_numeric = matches!(
        kind,
        PgExportCellKind::I16
            | PgExportCellKind::I32
            | PgExportCellKind::I64
            | PgExportCellKind::F32
            | PgExportCellKind::F64
    );
    pg_export_cell(row, i, kind).map(|v| {
        if is_numeric && is_xlsx_number_literal(&v) {
            XlsxCell::Number(v.into())
        } else {
            XlsxCell::Text(v.into())
        }
    })
}

fn pg_sql_text_literal(text: &str) -> String {
    format!("E'{}'", text.replace('\\', "\\\\").replace('\'', "''"))
}

impl ExportStrategy {
    /// PostgreSQL SQL dumps use the simple-query text protocol: PostgreSQL's own
    /// output/input representation retains NUMERIC, arrays, UUID, JSON, and BYTEA.
    /// This helper must only receive rows fetched with raw_sql (not binary queries).
    pub(in crate::commands::db_export) fn pg_sql_values(
        row: &sqlx::postgres::PgRow,
    ) -> Result<Vec<String>, String> {
        use sqlx::{Column, Row, TypeInfo, ValueRef};
        row.columns()
            .iter()
            .enumerate()
            .map(|(i, col)| {
                if row.try_get_raw(i).map_err(|e| e.to_string())?.is_null() {
                    return Ok("NULL".into());
                }
                if col.type_info().name().eq_ignore_ascii_case("MONEY") {
                    return Err(format!(
                        "列 {} 的 MONEY 值依赖服务器区域设置，暂不支持无损 SQL 导出",
                        col.name()
                    ));
                }
                let text: String = row
                    .try_get_unchecked(i)
                    .map_err(|e| format!("列 {} 无法无损导出: {e}", col.name()))?;
                Ok(pg_sql_text_literal(&text))
            })
            .collect()
    }

    pub(in crate::commands::db_export) async fn pg_prepare_sql_export(
        conn: &mut sqlx::postgres::PgConnection,
    ) -> Result<(), String> {
        for statement in [
            "SET DateStyle='ISO, YMD'",
            "SET IntervalStyle='postgres'",
            "SET extra_float_digits=3",
        ] {
            sqlx::query(statement)
                .execute(&mut *conn)
                .await
                .map_err(|e| format!("设置 PostgreSQL 导出格式失败: {e}"))?;
        }
        Ok(())
    }

    pub(in crate::commands::db_export) async fn pg_export_text(
        conn: &mut sqlx::postgres::PgConnection,
        sql: &str,
        ew: &mut EncodedWriter,
        fmt: &mut RowWriter<'_>,
        cancel: &Arc<AtomicBool>,
        app: &tauri::AppHandle,
        event: &str,
        start: Instant,
    ) -> Result<u64, String> {
        use sqlx::{Column, Row};
        let sql_dump = matches!(fmt, RowWriter::Sql { .. });
        if sql_dump {
            Self::pg_prepare_sql_export(conn).await?;
        }
        let mut stream = if sql_dump {
            sqlx::Executor::fetch(&mut *conn, sql)
        } else {
            sqlx::query(sql).fetch(&mut *conn)
        };
        let mut cols: Option<Vec<String>> = None;
        let mut cell_kinds: Vec<PgExportCellKind> = Vec::new();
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
                cell_kinds = pg_export_cell_kinds(row.columns());
                fmt.write_header_to(&mut out, &names)?;
                cols = Some(names);
            }
            let col_names = cols.as_ref().unwrap();
            let vals: Vec<Option<String>> = (0..col_names.len())
                .map(|i| pg_export_cell(&row, i, cell_kinds[i]))
                .collect();

            if sql_dump {
                let mut statement = String::new();
                write_sql_literals(fmt, &mut statement, col_names, &Self::pg_sql_values(&row)?)?;
                out.push_str(&statement.replacen(
                    ") VALUES (",
                    ") OVERRIDING SYSTEM VALUE VALUES (",
                    1,
                ));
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

    pub(in crate::commands::db_export) async fn pg_export_xlsx(
        conn: &mut sqlx::postgres::PgConnection,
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
        let mut cell_kinds: Vec<PgExportCellKind> = Vec::new();
        let mut rows = 0u64;

        while let Some(row) = stream
            .try_next()
            .await
            .map_err(|e| format!("查询失败: {e}"))?
        {
            if cols.is_none() {
                let names: Vec<String> =
                    row.columns().iter().map(|c| c.name().to_owned()).collect();
                cell_kinds = pg_export_cell_kinds(row.columns());
                xw.write_header(&names.iter().map(|s| Some(s.clone())).collect::<Vec<_>>())?;
                cols = Some(names);
            }
            let col_names = cols.as_ref().unwrap();
            let vals: Vec<Option<XlsxCell<'static>>> = (0..col_names.len())
                .map(|i| pg_xlsx_cell(&row, i, cell_kinds[i]))
                .collect();
            xw.write_row_cells(&vals)?;
            rows += 1;

            check_export_progress(rows, cancel, app, event, start)?;
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::pg_sql_text_literal;

    #[test]
    fn pg_sql_text_literal_preserves_backslashes_and_quotes() {
        assert_eq!(pg_sql_text_literal(r"\x00ff"), r"E'\\x00ff'");
        assert_eq!(pg_sql_text_literal(r"O'Reilly\docs"), r"E'O''Reilly\\docs'");
        assert_eq!(pg_sql_text_literal(""), "E''");
    }
}
