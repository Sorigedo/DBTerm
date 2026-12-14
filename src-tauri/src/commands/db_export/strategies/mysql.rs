use crate::models::ConnType;
use futures::TryStreamExt;
use std::{
    sync::{atomic::AtomicBool, Arc},
    time::Instant,
};

use super::super::{
    check_export_progress, emit_export_phase, flush_text_export_buffer, is_xlsx_number_literal,
    push_sql_insert, EncodedWriter, RowWriter, XlsxCell, XlsxWriter, TEXT_EXPORT_FLUSH_BYTES,
};
use super::ExportStrategy;

pub(super) fn supports(conn_type: &ConnType) -> bool {
    matches!(
        conn_type,
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
    )
}

pub(super) fn quote_identifier(identifier: &str) -> String {
    super::quote_backtick_identifier(identifier)
}

#[derive(Clone, Copy)]
enum MySqlExportCellKind {
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    F32,
    F64,
    Date,
    DateTime,
    MySqlTime,
    Json,
    Text,
    Bytes,
    UncheckedText,
    Unknown,
}

fn mysql_export_cell_kinds(columns: &[sqlx::mysql::MySqlColumn]) -> Vec<MySqlExportCellKind> {
    use sqlx::{Column, TypeInfo};
    columns
        .iter()
        .map(|col| {
            let ty = col.type_info().name().to_ascii_uppercase();
            match ty.as_str() {
                "TINYINT" => MySqlExportCellKind::I8,
                "SMALLINT" => MySqlExportCellKind::I16,
                "MEDIUMINT" | "INT" | "INTEGER" => MySqlExportCellKind::I32,
                "BIGINT" => MySqlExportCellKind::I64,
                "TINYINT UNSIGNED" => MySqlExportCellKind::U8,
                "SMALLINT UNSIGNED" => MySqlExportCellKind::U16,
                "MEDIUMINT UNSIGNED" | "INT UNSIGNED" | "INTEGER UNSIGNED" => {
                    MySqlExportCellKind::U32
                }
                "BIGINT UNSIGNED" => MySqlExportCellKind::U64,
                "FLOAT" => MySqlExportCellKind::F32,
                "DOUBLE" | "REAL" => MySqlExportCellKind::F64,
                "DATE" => MySqlExportCellKind::Date,
                "DATETIME" | "TIMESTAMP" => MySqlExportCellKind::DateTime,
                "TIME" => MySqlExportCellKind::MySqlTime,
                "CHAR" | "VARCHAR" | "TEXT" | "TINYTEXT" | "MEDIUMTEXT" | "LONGTEXT" | "ENUM"
                | "SET" => MySqlExportCellKind::Text,
                "JSON" => MySqlExportCellKind::Json,
                "BINARY" | "VARBINARY" | "BLOB" | "TINYBLOB" | "MEDIUMBLOB" | "LONGBLOB"
                | "BIT" => MySqlExportCellKind::Bytes,
                "DECIMAL" | "NEWDECIMAL" => MySqlExportCellKind::UncheckedText,
                _ => MySqlExportCellKind::Unknown,
            }
        })
        .collect()
}

fn mysql_export_cell(
    row: &sqlx::mysql::MySqlRow,
    i: usize,
    kind: MySqlExportCellKind,
) -> Option<String> {
    use sqlx::Row;
    match kind {
        MySqlExportCellKind::I8 => row
            .try_get::<Option<i8>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::I16 => row
            .try_get::<Option<i16>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::I32 => row
            .try_get::<Option<i32>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::I64 => row
            .try_get::<Option<i64>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::U8 => row
            .try_get::<Option<u8>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::U16 => row
            .try_get::<Option<u16>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::U32 => row
            .try_get::<Option<u32>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::U64 => row
            .try_get::<Option<u64>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::F32 => row
            .try_get::<Option<f32>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::F64 => row
            .try_get::<Option<f64>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::Date => row
            .try_get::<Option<chrono::NaiveDate>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::DateTime => row
            .try_get_unchecked::<Option<chrono::NaiveDateTime>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        MySqlExportCellKind::MySqlTime => row
            .try_get::<Option<sqlx::mysql::types::MySqlTime>, _>(i)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        // Native JSON has its own protocol type: String/Vec type checks reject it.
        // Decode its UTF-8 text directly, without parsing into floating-point JSON
        // values (which would round high-precision decimals or large integers).
        MySqlExportCellKind::Json => row.try_get_unchecked::<Option<String>, _>(i).ok().flatten(),
        MySqlExportCellKind::Text => row
            .try_get_unchecked::<Option<String>, _>(i)
            .ok()
            .flatten()
            .or_else(|| {
                row.try_get::<Option<Vec<u8>>, _>(i)
                    .ok()
                    .flatten()
                    .and_then(|b| String::from_utf8(b).ok())
            }),
        MySqlExportCellKind::Bytes => {
            row.try_get::<Option<Vec<u8>>, _>(i)
                .ok()
                .flatten()
                .map(|b| {
                    String::from_utf8(b)
                        .unwrap_or_else(|e| format!("0x{}", hex::encode(e.into_bytes())))
                })
        }
        MySqlExportCellKind::UncheckedText => row
            .try_get_unchecked::<Option<String>, _>(i)
            .ok()
            .flatten()
            .or_else(|| {
                row.try_get_unchecked::<Option<Vec<u8>>, _>(i)
                    .ok()
                    .flatten()
                    .and_then(|b| String::from_utf8(b).ok())
            }),
        MySqlExportCellKind::Unknown => crate::commands::query::mysql_cell(row, i),
    }
}

/// Never confuse a failed conversion with a genuine protocol NULL.
fn mysql_export_cell_checked(
    row: &sqlx::mysql::MySqlRow,
    i: usize,
    kind: MySqlExportCellKind,
) -> Result<Option<String>, String> {
    use sqlx::{Column, Decode, MySql, Row, TypeInfo, ValueRef};
    let fail = || {
        format!(
            "列 {}（{}）无法无损导出，已停止且未发布文件",
            row.column(i).name(),
            row.column(i).type_info().name()
        )
    };
    let raw = row.try_get_raw(i).map_err(|_| fail())?;
    if raw.is_null() {
        if matches!(
            kind,
            MySqlExportCellKind::Date | MySqlExportCellKind::DateTime
        ) && row.try_get_unchecked::<Vec<u8>, _>(i).is_ok()
        {
            return Err(fail());
        }
        return Ok(None);
    }
    if matches!(kind, MySqlExportCellKind::Bytes) {
        let bytes = <&[u8] as Decode<MySql>>::decode(raw).map_err(|_| fail())?;
        return Ok(Some(format!("0x{}", hex::encode(bytes))));
    }
    if row
        .column(i)
        .type_info()
        .name()
        .eq_ignore_ascii_case("YEAR")
    {
        return row
            .try_get_unchecked::<u16, _>(i)
            .map(|v| Some(v.to_string()))
            .map_err(|_| fail());
    }
    if row
        .column(i)
        .type_info()
        .name()
        .eq_ignore_ascii_case("BOOLEAN")
    {
        return row
            .try_get::<i8, _>(i)
            .map(|v| Some(v.to_string()))
            .or_else(|_| row.try_get::<u8, _>(i).map(|v| Some(v.to_string())))
            .map_err(|_| fail());
    }
    if matches!(kind, MySqlExportCellKind::Unknown) {
        return Err(fail());
    }
    mysql_export_cell(row, i, kind).map(Some).ok_or_else(fail)
}

fn mysql_xlsx_cell(
    row: &sqlx::mysql::MySqlRow,
    i: usize,
    kind: MySqlExportCellKind,
) -> Result<Option<XlsxCell<'static>>, String> {
    let is_numeric = matches!(
        kind,
        MySqlExportCellKind::I8
            | MySqlExportCellKind::I16
            | MySqlExportCellKind::I32
            | MySqlExportCellKind::I64
            | MySqlExportCellKind::U8
            | MySqlExportCellKind::U16
            | MySqlExportCellKind::U32
            | MySqlExportCellKind::U64
            | MySqlExportCellKind::F32
            | MySqlExportCellKind::F64
            | MySqlExportCellKind::UncheckedText
    );
    Ok(mysql_export_cell_checked(row, i, kind)?.map(|v| {
        if is_numeric && is_xlsx_number_literal(&v) {
            XlsxCell::Number(std::borrow::Cow::Owned(v))
        } else {
            XlsxCell::Text(std::borrow::Cow::Owned(v))
        }
    }))
}

fn mysql_sql_text_literal(text: &str) -> String {
    format!("CONVERT(X'{}' USING utf8mb4)", hex::encode(text.as_bytes()))
}

impl ExportStrategy {
    pub(in crate::commands::db_export) fn mysql_export_values_checked(
        row: &sqlx::mysql::MySqlRow,
    ) -> Result<Vec<Option<String>>, String> {
        use sqlx::Row;
        let kinds = mysql_export_cell_kinds(row.columns());
        (0..kinds.len())
            .map(|i| mysql_export_cell_checked(row, i, kinds[i]))
            .collect()
    }

    /// SQL values must retain type information: display text cannot distinguish a BLOB
    /// from text beginning with `0x`, or a decode failure from a database NULL.
    pub(in crate::commands::db_export) fn mysql_sql_values(
        row: &sqlx::mysql::MySqlRow,
    ) -> Result<Vec<String>, String> {
        use sqlx::{Column, Row, TypeInfo, ValueRef};
        let kinds = mysql_export_cell_kinds(row.columns());
        row.columns().iter().enumerate().map(|(i, col)| {
            let fail = || format!("列 {}（{}）无法无损导出，已终止导出", col.name(), col.type_info().name());
            if row.try_get_raw(i).map_err(|_| fail())?.is_null() {
                // sqlx reports zero dates as NULL too. A direct bytes decode succeeds
                // for a zero date but fails for a genuine protocol NULL.
                if matches!(kinds[i], MySqlExportCellKind::Date | MySqlExportCellKind::DateTime)
                    && row.try_get_unchecked::<Vec<u8>, _>(i).is_ok() {
                    return Err(fail());
                }
                return Ok("NULL".into());
            }
            let kind = kinds[i];
            // Raw result ENUM/SET text does not retain member identity (empty and
            // comma-bearing members collide). Table exports use numeric projections.
            if matches!(col.type_info().name(), "ENUM" | "SET") {
                return Err(format!("列 {} 的 ENUM/SET 文本无法证明成员身份，请使用表 SQL 导出（内部序号/位图投影）或显式 CAST AS UNSIGNED 后导出", col.name()));
            }
            if matches!(kind, MySqlExportCellKind::Bytes) {
                let bytes: Vec<u8> = row.try_get_unchecked(i).map_err(|_| fail())?;
                if col.type_info().name().eq_ignore_ascii_case("BIT") {
                    if bytes.len() > 8 { return Err(fail()); }
                    let value = bytes.iter().fold(0u64, |n, b| (n << 8) | u64::from(*b));
                    return Ok(value.to_string());
                }
                return Ok(format!("X'{}'", hex::encode(bytes)));
            }
            let value = if col.type_info().name().eq_ignore_ascii_case("BOOLEAN") {
                row.try_get::<i8, _>(i).map(|n| n.to_string())
                    .or_else(|_| row.try_get::<u8, _>(i).map(|n| n.to_string())).map_err(|_| fail())?
            } else if col.type_info().name().eq_ignore_ascii_case("YEAR") {
                row.try_get_unchecked::<u16, _>(i).map(|n| n.to_string()).map_err(|_| fail())?
            } else {
                if matches!(kind, MySqlExportCellKind::Unknown) { return Err(fail()); }
                mysql_export_cell(row, i, kind).ok_or_else(fail)?
            };
            if matches!(kind, MySqlExportCellKind::I8 | MySqlExportCellKind::I16 | MySqlExportCellKind::I32
                | MySqlExportCellKind::I64 | MySqlExportCellKind::U8 | MySqlExportCellKind::U16
                | MySqlExportCellKind::U32 | MySqlExportCellKind::U64 | MySqlExportCellKind::F32
                | MySqlExportCellKind::F64 | MySqlExportCellKind::UncheckedText)
                || matches!(col.type_info().name(), "YEAR" | "BOOLEAN") {
                return Ok(value);
            }
            // Hex-encoded UTF-8 text is independent of NO_BACKSLASH_ESCAPES and
            // preserves NUL, backslashes, quotes, empty strings, and literal "0x...".
            Ok(mysql_sql_text_literal(&value))
        }).collect()
    }

    pub(in crate::commands::db_export) async fn mysql_export_session_header(
        conn: &mut sqlx::mysql::MySqlConnection,
    ) -> Result<String, String> {
        let mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
            .fetch_one(&mut *conn)
            .await
            .map_err(|e| format!("读取导出 SQL 模式失败: {e}"))?;
        sqlx::query("SET time_zone = '+00:00'")
            .execute(conn)
            .await
            .map_err(|e| format!("设置导出时区失败: {e}"))?;
        Ok(format!("SET @DBTERM_OLD_SQL_MODE=@@SESSION.sql_mode;\nSET @DBTERM_OLD_TIME_ZONE=@@SESSION.time_zone;\nSET SQL_MODE=CONCAT(CONVERT(X'{}' USING utf8mb4), ',NO_AUTO_VALUE_ON_ZERO');\nSET TIME_ZONE='+00:00';\n", hex::encode(mode.as_bytes())))
    }

    pub(in crate::commands::db_export) const MYSQL_EXPORT_SESSION_FOOTER: &str =
        "SET SQL_MODE=@DBTERM_OLD_SQL_MODE;\nSET TIME_ZONE=@DBTERM_OLD_TIME_ZONE;\n";

    /// Explicit columns include INVISIBLE data and omit server-generated values.
    pub(in crate::commands::db_export) async fn mysql_export_projection(
        conn: &mut sqlx::mysql::MySqlConnection,
        target: &str,
    ) -> Result<String, String> {
        use sqlx::Row;
        let rows = sqlx::query(&format!("SHOW FULL COLUMNS FROM {target}"))
            .fetch_all(conn)
            .await
            .map_err(|e| format!("读取导出列失败: {e}"))?;
        let mut columns = Vec::new();
        for row in rows {
            let extra: String = row
                .try_get("Extra")
                .map_err(|e| format!("读取导出列属性失败: {e}"))?;
            let extra = extra.to_ascii_uppercase();
            if extra.contains("VIRTUAL GENERATED")
                || extra.contains("STORED GENERATED")
                || extra.contains("PERSISTENT GENERATED")
            {
                continue;
            }
            let name: String = row
                .try_get("Field")
                .map_err(|e| format!("读取导出列名称失败: {e}"))?;
            let quoted = quote_identifier(&name);
            // SHOW FULL COLUMNS may flag Type as binary/BLOB (notably ENUM/SET).
            // Its documented textual metadata still requires valid UTF-8; never decode lossily.
            let kind: String = row
                .try_get_unchecked("Type")
                .map_err(|e| format!("读取导出列类型失败: {e}"))?;
            let kind = kind.to_ascii_lowercase();
            columns.push(if kind.starts_with("enum(") || kind.starts_with("set(") {
                // Preserve ordinal/bitmask, including an empty member and ENUM zero.
                format!("CAST({quoted} AS UNSIGNED) AS {quoted}")
            } else {
                quoted
            });
        }
        if columns.is_empty() {
            return Err("表没有可导出的非生成列".into());
        }
        Ok(columns.join(", "))
    }

    pub(in crate::commands::db_export) async fn mysql_export_text(
        conn: &mut sqlx::mysql::MySqlConnection,
        sql: &str,
        ew: &mut EncodedWriter,
        fmt: &mut RowWriter<'_>,
        cancel: &Arc<AtomicBool>,
        app: &tauri::AppHandle,
        event: &str,
        start: Instant,
    ) -> Result<u64, String> {
        use sqlx::{Column, Row};
        let session_header = if matches!(fmt, RowWriter::Sql { .. }) {
            Some(Self::mysql_export_session_header(conn).await?)
        } else {
            None
        };
        let mut stream = sqlx::query(sql).fetch(&mut *conn);
        let mut cols: Option<Vec<String>> = None;
        let mut cell_kinds: Vec<MySqlExportCellKind> = Vec::new();
        let mut rows = 0u64;
        let mut out = String::with_capacity(TEXT_EXPORT_FLUSH_BYTES + 64 * 1024);

        if let Some(header) = &session_header {
            out.push_str(header);
        }

        while let Some(row) = stream
            .try_next()
            .await
            .map_err(|e| format!("查询失败: {e}"))?
        {
            if cols.is_none() {
                let names: Vec<String> =
                    row.columns().iter().map(|c| c.name().to_owned()).collect();
                cell_kinds = mysql_export_cell_kinds(row.columns());
                fmt.write_header_to(&mut out, &names)?;
                cols = Some(names);
            }
            let col_names = cols.as_ref().unwrap();
            let vals: Vec<Option<String>> = (0..col_names.len())
                .map(|i| mysql_export_cell_checked(&row, i, cell_kinds[i]))
                .collect::<Result<_, _>>()?;

            if let RowWriter::Sql { table, quote, .. } = fmt {
                let values = Self::mysql_sql_values(&row)?;
                push_sql_insert(&mut out, table, *quote, col_names, &values);
            } else {
                fmt.write_row_to(&mut out, col_names, &vals)?;
            }
            rows += 1;

            if out.len() >= TEXT_EXPORT_FLUSH_BYTES {
                flush_text_export_buffer(ew, &mut out)?;
            }
            check_export_progress(rows, cancel, app, event, start)?;
        }
        if session_header.is_some() {
            out.push_str(Self::MYSQL_EXPORT_SESSION_FOOTER);
        }
        flush_text_export_buffer(ew, &mut out)?;
        Ok(rows)
    }

    pub(in crate::commands::db_export) async fn mysql_export_xlsx(
        conn: &mut sqlx::mysql::MySqlConnection,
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
        let mut cell_kinds: Vec<MySqlExportCellKind> = Vec::new();
        let mut rows = 0u64;

        while let Some(row) = stream
            .try_next()
            .await
            .map_err(|e| format!("查询失败: {e}"))?
        {
            if cols.is_none() {
                let names: Vec<String> =
                    row.columns().iter().map(|c| c.name().to_owned()).collect();
                cell_kinds = mysql_export_cell_kinds(row.columns());
                xw.write_header(&names.iter().map(|s| Some(s.clone())).collect::<Vec<_>>())?;
                emit_export_phase(app, event, "writing");
                cols = Some(names);
            }
            let col_names = cols.as_ref().unwrap();
            let vals: Vec<Option<XlsxCell<'static>>> = (0..col_names.len())
                .map(|i| mysql_xlsx_cell(&row, i, cell_kinds[i]))
                .collect::<Result<_, _>>()?;
            xw.write_row_cells(&vals)?;
            rows += 1;

            check_export_progress(rows, cancel, app, event, start)?;
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::db_export::archive_tests::unique_id;
    use crate::commands::db_export::{
        mysql_export_projection, mysql_export_session_header, mysql_export_values_checked,
        mysql_sql_values, MYSQL_EXPORT_SESSION_FOOTER,
    };

    #[test]
    fn mysql_sql_text_literal_preserves_controls_and_hex_like_text() {
        assert_eq!(
            mysql_sql_text_literal("0xABCD\0\\'中"),
            "CONVERT(X'307841424344005c27e4b8ad' USING utf8mb4)"
        );
        assert_eq!(mysql_sql_text_literal(""), "CONVERT(X'' USING utf8mb4)");
    }

    #[tokio::test]
    #[ignore = "requires DBTERM_EXPORT_TEST_URL pointing at disposable MySQL"]
    async fn mysql_sql_export_preserves_enum_and_set_internal_members() {
        use sqlx::{Column, Connection, Row};
        let url = std::env::var("DBTERM_EXPORT_TEST_URL").unwrap();
        let mut conn = sqlx::mysql::MySqlConnection::connect(&url).await.unwrap();
        sqlx::query("SET sql_mode=''")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("CREATE TEMPORARY TABLE dbterm_members_src(id INT PRIMARY KEY, s SET('','a'), e ENUM('','x','1','2'))").execute(&mut conn).await.unwrap();
        sqlx::query("CREATE TEMPORARY TABLE dbterm_members_dst LIKE dbterm_members_src")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO dbterm_members_src VALUES(1,0,0),(2,1,1),(3,3,2),(4,NULL,NULL),(5,2,3),(6,3,4)").execute(&mut conn).await.unwrap();
        let raw = sqlx::query("SELECT s,e FROM dbterm_members_src WHERE id=2")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert!(
            mysql_sql_values(&raw).is_err(),
            "ambiguous raw member text must fail rather than generate changed data"
        );
        let projection = mysql_export_projection(&mut conn, "dbterm_members_src")
            .await
            .unwrap();
        let rows = sqlx::query(&format!(
            "SELECT {projection} FROM dbterm_members_src ORDER BY id"
        ))
        .fetch_all(&mut conn)
        .await
        .unwrap();
        let columns = rows[0]
            .columns()
            .iter()
            .map(|c| quote_identifier(c.name()))
            .collect::<Vec<_>>()
            .join(",");
        for row in rows {
            let values = mysql_sql_values(&row).unwrap();
            sqlx::query(&format!(
                "INSERT INTO dbterm_members_dst ({columns}) VALUES({})",
                values.join(",")
            ))
            .execute(&mut conn)
            .await
            .unwrap();
        }
        let mut signatures = Vec::new();
        for table in ["dbterm_members_src", "dbterm_members_dst"] {
            let values: Vec<(i32, Option<u64>, Option<u64>)> = sqlx::query_as(&format!(
                "SELECT id,CAST(s AS UNSIGNED),CAST(e AS UNSIGNED) FROM {table} ORDER BY id"
            ))
            .fetch_all(&mut conn)
            .await
            .unwrap();
            signatures.push(values);
        }
        assert_eq!(
            signatures[0], signatures[1],
            "export must preserve selected empty SET/ENUM members and error zero"
        );
    }

    #[tokio::test]
    #[ignore = "requires DBTERM_EXPORT_TEST_URL pointing at disposable MySQL"]
    async fn mysql_json_export_round_trips_csv_sql_and_xlsx_without_number_rounding() {
        use sqlx::{Connection, Row};
        let mut conn = sqlx::mysql::MySqlConnection::connect(
            &std::env::var("DBTERM_EXPORT_TEST_URL").unwrap(),
        )
        .await
        .unwrap();
        sqlx::query("CREATE TEMPORARY TABLE dbterm_json_src(id INT PRIMARY KEY, extra JSON)")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("CREATE TEMPORARY TABLE dbterm_json_dst LIKE dbterm_json_src")
            .execute(&mut conn)
            .await
            .unwrap();
        let documents = [
            Some(
                r#"{"中文":"逗号,引号\"换行\n反斜杠\\","large":18446744073709551615,"decimal":0.12345678901234567890123456789}"#,
            ),
            Some("null"),
            None,
            Some(r#"[true,false,{},[],"",0]"#),
            Some(r#""字符串""#),
            Some("18446744073709551615"),
        ];
        for (id, document) in documents.iter().enumerate() {
            sqlx::query("INSERT INTO dbterm_json_src VALUES(?,CAST(? AS JSON))")
                .bind(id as i32)
                .bind(document)
                .execute(&mut conn)
                .await
                .unwrap();
        }
        let rows=sqlx::query("SELECT id,extra,CAST(extra AS CHAR CHARACTER SET utf8mb4) AS expected FROM dbterm_json_src ORDER BY id").fetch_all(&mut conn).await.unwrap();
        let mut writer = RowWriter::Csv { sep: b',' };
        let columns = vec!["id".into(), "extra".into()];
        let mut csv = String::new();
        writer.write_header_to(&mut csv, &columns).unwrap();
        for row in &rows {
            let values = mysql_export_values_checked(row).expect("valid native JSON must export");
            let expected: Option<String> = row.try_get(2).unwrap();
            assert_eq!(
                values[1], expected,
                "preserve exact server JSON text, including decimal digits"
            );
            writer
                .write_row_to(&mut csv, &columns, &values[..2])
                .unwrap();
            let kinds = mysql_export_cell_kinds(row.columns());
            match mysql_xlsx_cell(row, 1, kinds[1]).unwrap() {
                Some(XlsxCell::Text(actual)) => {
                    assert_eq!(Some(actual.as_ref()), expected.as_deref())
                }
                None => assert!(expected.is_none()),
                _ => panic!("JSON must remain text in Excel"),
            }
            let sql = mysql_sql_values(row).expect("JSON must also export as SQL");
            sqlx::query(&format!(
                "INSERT INTO dbterm_json_dst VALUES({},{})",
                sql[0], sql[1]
            ))
            .execute(&mut conn)
            .await
            .unwrap();
        }
        let records = csv::Reader::from_reader(csv.as_bytes())
            .records()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(records.len(), documents.len());
        for (row, record) in rows.iter().zip(records) {
            let expected: Option<String> = row.try_get(2).unwrap();
            assert_eq!(&record[1], expected.as_deref().unwrap_or(""));
        }
        let source: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT CAST(extra AS CHAR CHARACTER SET utf8mb4) FROM dbterm_json_src ORDER BY id",
        )
        .fetch_all(&mut conn)
        .await
        .unwrap();
        let target: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT CAST(extra AS CHAR CHARACTER SET utf8mb4) FROM dbterm_json_dst ORDER BY id",
        )
        .fetch_all(&mut conn)
        .await
        .unwrap();
        assert_eq!(source, target);
        assert_eq!(source[1].as_deref(), Some("null"));
        assert_eq!(source[2], None);
    }

    #[tokio::test]
    #[ignore = "requires DBTERM_EXPORT_TEST_URL pointing at disposable MySQL"]
    async fn mysql_tabular_exports_never_silently_turn_decode_errors_into_null() {
        use sqlx::{Connection, Row};
        let url = std::env::var("DBTERM_EXPORT_TEST_URL").unwrap();
        let mut conn = sqlx::mysql::MySqlConnection::connect(&url).await.unwrap();
        sqlx::query("SET sql_mode=''")
            .execute(&mut conn)
            .await
            .unwrap();
        let row=sqlx::query("SELECT CAST('0000-00-00' AS DATE) AS bad_date, NULL AS genuine_null, X'4142' AS raw, '0x4142' AS text").fetch_one(&mut conn).await.unwrap();
        let kinds = mysql_export_cell_kinds(row.columns());
        assert!(mysql_export_cell_checked(&row, 0, kinds[0]).is_err());
        assert!(mysql_export_values_checked(&row).is_err());
        assert_eq!(mysql_export_cell_checked(&row, 1, kinds[1]).unwrap(), None);
        assert_eq!(
            mysql_export_cell_checked(&row, 2, kinds[2])
                .unwrap()
                .as_deref(),
            Some("0x4142")
        );
        assert_eq!(
            mysql_export_cell_checked(&row, 3, kinds[3])
                .unwrap()
                .as_deref(),
            Some("0x4142")
        );
        let spatial = sqlx::query("SELECT ST_GeomFromText('POINT(1 2)') AS geom")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let kinds = mysql_export_cell_kinds(spatial.columns());
        assert!(mysql_export_cell_checked(&spatial, 0, kinds[0]).is_err());
        sqlx::query("CREATE TEMPORARY TABLE dbterm_tabular_year(y YEAR, b TINYINT(1))")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO dbterm_tabular_year VALUES(2026,-1)")
            .execute(&mut conn)
            .await
            .unwrap();
        let row = sqlx::query("SELECT * FROM dbterm_tabular_year")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        let kinds = mysql_export_cell_kinds(row.columns());
        assert_eq!(
            mysql_export_cell_checked(&row, 0, kinds[0])
                .unwrap()
                .as_deref(),
            Some("2026")
        );
        assert_eq!(
            mysql_export_cell_checked(&row, 1, kinds[1])
                .unwrap()
                .as_deref(),
            Some("-1")
        );
    }

    #[tokio::test]
    #[ignore = "requires disposable MySQL DBTERM_EXPORT_TEST_URL"]
    async fn mysql_export_format_matrix_reads_back_typed_values() {
        use calamine::Reader;
        use sqlx::{Column, Connection, Row};
        let mut conn = sqlx::mysql::MySqlConnection::connect(
            &std::env::var("DBTERM_EXPORT_TEST_URL").unwrap(),
        )
        .await
        .unwrap();
        sqlx::query("CREATE TEMPORARY TABLE dbterm_format_matrix (id INT PRIMARY KEY, ti TINYINT, si SMALLINT, mi MEDIUMINT, bi BIGINT, ui BIGINT UNSIGNED, deci DECIMAL(40,20), f FLOAT, d DOUBLE, txt LONGTEXT, raw LONGBLOB, bits BIT(64), dt DATETIME(6), day DATE, tm TIME(6), yr YEAR, e ENUM('','a,b','中文'), s SET('a','b'), extra JSON, empty_text TEXT, null_text TEXT)").execute(&mut conn).await.unwrap();
        let text = "中文😀,引号\"\t制表符\n换行\r\n反斜杠\\|管道 <tag> _x0041_";
        let raw = vec![0u8, 255, 65, 10, 13, 9];
        sqlx::query("INSERT INTO dbterm_format_matrix VALUES(1,-128,-32768,-8388608,-9223372036854775808,18446744073709551615,12345678901234567890.12345678901234567890,1.25,-1.5e100,?,?,18446744073709551615,'2024-02-29 12:34:56.123456','2024-02-29','-837:59:59.123456',2026,'a,b','a,b',JSON_OBJECT('中文','a,b'),'',NULL)").bind(text).bind(&raw).execute(&mut conn).await.unwrap();
        sqlx::query("INSERT INTO dbterm_format_matrix(id) VALUES(2)")
            .execute(&mut conn)
            .await
            .unwrap();
        let rows = sqlx::query("SELECT * FROM dbterm_format_matrix ORDER BY id")
            .fetch_all(&mut conn)
            .await
            .unwrap();
        let columns = rows[0]
            .columns()
            .iter()
            .map(|c| c.name().to_string())
            .collect::<Vec<_>>();
        let values = rows
            .iter()
            .map(mysql_export_values_checked)
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let cell = |name: &str| {
            values[0][columns.iter().position(|c| c == name).unwrap()]
                .as_deref()
                .unwrap()
        };
        assert_eq!(cell("bi"), "-9223372036854775808");
        assert_eq!(cell("ui"), "18446744073709551615");
        assert_eq!(cell("deci"), "12345678901234567890.12345678901234567890");
        assert_eq!(cell("txt"), text);
        assert_eq!(cell("raw"), "0x00ff410a0d09");
        assert_eq!(cell("bits"), "0xffffffffffffffff");
        assert_eq!(cell("dt"), "2024-02-29 12:34:56.123456");
        assert_eq!(cell("tm"), "-837:59:59.123456");
        assert_eq!(cell("e"), "a,b");
        assert_eq!(cell("s"), "a,b");
        for sep in [b',', b'\t'] {
            let mut out = String::new();
            let mut writer = RowWriter::Csv { sep };
            writer.write_header_to(&mut out, &columns).unwrap();
            for row in &values {
                writer.write_row_to(&mut out, &columns, row).unwrap();
            }
            let mut reader = csv::ReaderBuilder::new()
                .delimiter(sep)
                .from_reader(out.as_bytes());
            assert_eq!(
                reader.headers().unwrap().iter().collect::<Vec<_>>(),
                columns.iter().map(String::as_str).collect::<Vec<_>>()
            );
            let records = reader.records().collect::<Result<Vec<_>, _>>().unwrap();
            assert_eq!(records.len(), values.len());
            for (record, row) in records.iter().zip(&values) {
                for (actual, expected) in record.iter().zip(row) {
                    assert_eq!(actual, expected.as_deref().unwrap_or(""));
                }
            }
        }
        for mut writer in [RowWriter::Json { wrote_any: false }, RowWriter::Jsonl] {
            let lines = matches!(writer, RowWriter::Jsonl);
            let mut out = String::new();
            writer.write_header_to(&mut out, &columns).unwrap();
            for row in &values {
                writer.write_row_to(&mut out, &columns, row).unwrap();
            }
            writer.write_finish_to(&mut out);
            let objects: Vec<serde_json::Value> = if lines {
                out.lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect()
            } else {
                serde_json::from_str(&out).unwrap()
            };
            assert_eq!(objects.len(), values.len());
            for (object, row) in objects.iter().zip(&values) {
                for (column, expected) in columns.iter().zip(row) {
                    assert_eq!(
                        &object[column],
                        &expected
                            .as_ref()
                            .map(|v| serde_json::Value::String(v.clone()))
                            .unwrap_or(serde_json::Value::Null)
                    );
                }
            }
        }
        let path = std::env::temp_dir().join(format!("{}.xlsx", unique_id("format-matrix")));
        let mut writer = XlsxWriter::new(std::fs::File::create(&path).unwrap()).unwrap();
        writer
            .write_header(&columns.iter().map(|c| Some(c.clone())).collect::<Vec<_>>())
            .unwrap();
        for row in &rows {
            let kinds = mysql_export_cell_kinds(row.columns());
            let cells = (0..kinds.len())
                .map(|i| mysql_xlsx_cell(row, i, kinds[i]))
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            writer.write_row_cells(&cells).unwrap();
        }
        writer.finish().unwrap();
        let mut workbook: calamine::Xlsx<_> = calamine::open_workbook(&path).unwrap();
        let range = workbook.worksheet_range_at(0).unwrap().unwrap();
        for (r, row) in values.iter().enumerate() {
            for (c, expected) in row.iter().enumerate() {
                let actual = range
                    .get_value(((r + 1) as u32, c as u32))
                    .unwrap_or(&calamine::Data::Empty);
                match actual {
                    calamine::Data::String(v) => {
                        assert_eq!(Some(v), expected.as_ref(), "xlsx {r}/{c}")
                    }
                    calamine::Data::Float(v) => {
                        assert_eq!(*v, expected.as_ref().unwrap().parse::<f64>().unwrap())
                    }
                    calamine::Data::Int(v) => {
                        assert_eq!(*v, expected.as_ref().unwrap().parse::<i64>().unwrap())
                    }
                    calamine::Data::Empty => assert!(expected.is_none()),
                    other => panic!("unexpected Excel cell {other:?}"),
                }
            }
        }
        drop(workbook);
        std::fs::remove_file(path).unwrap();
        let mut md = RowWriter::Md;
        let mut out = String::new();
        md.write_header_to(&mut out, &columns).unwrap();
        for row in &values {
            md.write_row_to(&mut out, &columns, row).unwrap();
        }
        assert_eq!(
            out.lines().count(),
            4,
            "Markdown retains one physical row per record"
        );
        assert!(out.contains("12345678901234567890.12345678901234567890"));
        assert!(out.contains("\\|管道"));
    }

    #[tokio::test]
    #[ignore = "requires disposable MySQL DBTERM_EXPORT_TEST_URL"]
    async fn mysql_xlsx_large_ids_and_decimals_are_text_with_exact_digits() {
        use sqlx::{Connection, Row};
        let url = std::env::var("DBTERM_EXPORT_TEST_URL").unwrap();
        let mut conn = sqlx::mysql::MySqlConnection::connect(&url).await.unwrap();
        let row=sqlx::query("SELECT CAST(18446744073709551615 AS UNSIGNED) AS id,CAST(123456789012345.12345678 AS DECIMAL(23,8)) AS amount,CAST(123.5 AS DECIMAL(5,1)) AS ordinary").fetch_one(&mut conn).await.unwrap();
        let kinds = mysql_export_cell_kinds(row.columns());
        let cells = (0..kinds.len())
            .map(|i| mysql_xlsx_cell(&row, i, kinds[i]))
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(matches!(&cells[0],Some(XlsxCell::Text(v)) if v.as_ref()=="18446744073709551615"));
        assert!(matches!(&cells[1],Some(XlsxCell::Text(v)) if v.as_ref()=="123456789012345.12345678"));
        assert!(matches!(&cells[2],Some(XlsxCell::Number(v)) if v.as_ref()=="123.5"));
        let path = std::env::temp_dir().join(format!("{}.xlsx", unique_id("exact-ids")));
        let mut writer = XlsxWriter::new(std::fs::File::create(&path).unwrap()).unwrap();
        writer
            .write_header(&[
                Some("id".into()),
                Some("amount".into()),
                Some("ordinary".into()),
            ])
            .unwrap();
        writer.write_row_cells(&cells).unwrap();
        writer.finish().unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut xml = String::new();
        use std::io::Read;
        zip.by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains("18446744073709551615</t>"));
        assert!(xml.contains("123456789012345.12345678</t>"));
        assert!(xml.contains("<v>123.5</v>"));
        drop(zip);
        std::fs::remove_file(path).unwrap();
    }

    /// Opt-in integration test. Only an explicitly supplied disposable database is used.
    #[tokio::test]
    #[ignore = "requires DBTERM_EXPORT_TEST_URL pointing at a disposable MySQL 8 database"]
    async fn mysql_sql_export_round_trips_typed_values() {
        use sqlx::{Connection, Row};
        let url = std::env::var("DBTERM_EXPORT_TEST_URL").expect("disposable MySQL URL required");
        let mut conn = sqlx::mysql::MySqlConnection::connect(&url).await.unwrap();
        sqlx::query("SET SQL_MODE='NO_BACKSLASH_ESCAPES,ANSI_QUOTES,NO_AUTO_VALUE_ON_ZERO'")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("SET time_zone = '+08:00'")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("CREATE TEMPORARY TABLE dbterm_export_src (id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY, txt TEXT, raw VARBINARY(20), empty_raw BLOB, bits BIT(64), num BIGINT UNSIGNED, deci DECIMAL(30,10), day DATE, stamp TIMESTAMP(6), duration TIME(6), hidden VARCHAR(20) INVISIBLE, derived INT GENERATED ALWAYS AS (LENGTH(txt)) VIRTUAL)")
            .execute(&mut conn).await.unwrap();
        sqlx::query("INSERT INTO dbterm_export_src (id,txt,raw,empty_raw,bits,num,deci,day,stamp,duration,hidden) VALUES (0,CONVERT(X'307841424344005c2722e4b8ad' USING utf8mb4),X'0041ff5c27',X'',18446744073709551615,18446744073709551615,12345678901234567890.1234567890,'2024-02-29','2024-02-29 12:13:14.123456','-838:59:59.123456','invisible'),(1,'',NULL,NULL,0,0,0,NULL,NULL,NULL,NULL)")
            .execute(&mut conn).await.unwrap();
        sqlx::query("CREATE TEMPORARY TABLE dbterm_export_dst LIKE dbterm_export_src")
            .execute(&mut conn)
            .await
            .unwrap();
        let header = mysql_export_session_header(&mut conn).await.unwrap();
        let projection = mysql_export_projection(&mut conn, "dbterm_export_src")
            .await
            .unwrap();
        assert!(projection.contains("`hidden`"));
        assert!(!projection.contains("derived"));
        let rows = sqlx::query(&format!(
            "SELECT {projection} FROM dbterm_export_src ORDER BY id"
        ))
        .fetch_all(&mut conn)
        .await
        .unwrap();
        let values = rows
            .iter()
            .map(mysql_sql_values)
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(values[0][2], "X'0041ff5c27'");
        assert_eq!(values[0][3], "X''");
        assert_eq!(values[0][4], "18446744073709551615");
        assert_eq!(values[1][2], "NULL");
        sqlx::query("SET SQL_MODE='STRICT_ALL_TABLES';")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("SET time_zone = '-05:00'")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::raw_sql(&header).execute(&mut conn).await.unwrap();
        for row in values {
            sqlx::query(&format!(
                "INSERT INTO dbterm_export_dst ({projection}) VALUES ({})",
                row.join(", ")
            ))
            .execute(&mut conn)
            .await
            .unwrap();
        }
        let signature = |table: &str| {
            format!("SELECT CONCAT_WS('|',id,COALESCE(HEX(txt),'NULL'),COALESCE(HEX(raw),'NULL'),COALESCE(HEX(empty_raw),'NULL'),bits+0,num,deci,COALESCE(CAST(day AS CHAR),'NULL'),COALESCE(CAST(stamp AS CHAR),'NULL'),COALESCE(CAST(duration AS CHAR),'NULL'),COALESCE(HEX(hidden),'NULL'),derived) FROM {table} ORDER BY id")
        };
        let source: Vec<String> = sqlx::query_scalar(&signature("dbterm_export_src"))
            .fetch_all(&mut conn)
            .await
            .unwrap();
        let target: Vec<String> = sqlx::query_scalar(&signature("dbterm_export_dst"))
            .fetch_all(&mut conn)
            .await
            .unwrap();
        assert_eq!(source, target);
        let zero = sqlx::query("SELECT CAST('0000-00-00' AS DATE) AS zero_date")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert!(
            mysql_sql_values(&zero).is_err(),
            "zero date must never become NULL"
        );
        let spatial = sqlx::query("SELECT ST_GeomFromText('POINT(1 2)') AS geometry")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert!(
            mysql_sql_values(&spatial).is_err(),
            "unsupported types must never become NULL"
        );
        sqlx::raw_sql(MYSQL_EXPORT_SESSION_FOOTER)
            .execute(&mut conn)
            .await
            .unwrap();
        let restored: String = sqlx::query_scalar("SELECT @@SESSION.time_zone")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(restored, "-05:00");
        assert_eq!(rows[0].columns().len(), 11);
        sqlx::query("CREATE TEMPORARY TABLE dbterm_export_year (y YEAR, signed_flag TINYINT(1), unsigned_flag TINYINT(1) UNSIGNED)").execute(&mut conn).await.unwrap();
        sqlx::query("INSERT INTO dbterm_export_year VALUES (0,-1,255)")
            .execute(&mut conn)
            .await
            .unwrap();
        let year = sqlx::query("SELECT * FROM dbterm_export_year")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(mysql_sql_values(&year).unwrap(), vec!["0", "-1", "255"]);
    }
}
