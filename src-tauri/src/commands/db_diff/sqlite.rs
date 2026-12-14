use super::strategy::{ColumnSignature, DataDiffStrategy, RowBatch, TableTarget};
use crate::models::{ConnConfig, ConnType};
use sqlx::ConnectOptions;

const CHUNK: u64 = 2_000;

struct SqliteStrategy {
    conn: sqlx::sqlite::SqliteConnection,
    schema: String,
    table: String,
    table_ref: String,
    primary_keys: Vec<String>,
    expected_columns: Option<Vec<String>>,
    projection: Option<String>,
    transaction_started: bool,
}

pub(super) async fn open(
    config: &ConnConfig,
    _password: Option<&str>,
    target: TableTarget,
) -> Result<Box<dyn DataDiffStrategy>, String> {
    if config.conn_type != ConnType::Sqlite {
        return Err("SQLite 对比策略收到非 SQLite 连接".into());
    }
    let url = super::super::query::sqlite_url(config)?;
    use std::str::FromStr;
    let conn = sqlx::sqlite::SqliteConnectOptions::from_str(&url)
        .map_err(|error| format!("SQLite URL 解析失败: {error}"))?
        .read_only(true)
        .busy_timeout(std::time::Duration::from_secs(30))
        .log_statements(log::LevelFilter::Off)
        .connect()
        .await
        .map_err(|error| format!("SQLite 连接失败: {error}"))?;

    let schema = if target.schema.is_empty() {
        "main"
    } else {
        &target.schema
    }
    .to_string();
    if schema != "main" {
        return Err(
            "SQLite 数据对比当前仅支持主数据库 main；附加数据库不会自动复制到专用只读连接".into(),
        );
    }
    let table_ref = q(&target.table);
    Ok(Box::new(SqliteStrategy {
        conn,
        schema,
        table: target.table,
        table_ref,
        primary_keys: target.primary_keys,
        expected_columns: None,
        projection: None,
        transaction_started: false,
    }))
}

#[async_trait::async_trait]
impl DataDiffStrategy for SqliteStrategy {
    async fn prepare(&mut self) -> Result<Vec<ColumnSignature>, String> {
        use futures::TryStreamExt;
        use sqlx::Row;

        sqlx::Executor::execute(&mut self.conn, "BEGIN")
            .await
            .map_err(|error| format!("开启 SQLite 对比快照失败: {error}"))?;
        self.transaction_started = true;

        if self.primary_keys.is_empty() {
            return Err("主键列不能为空".into());
        }
        let key_order = self
            .primary_keys
            .iter()
            .map(|key| q(key))
            .collect::<Vec<_>>()
            .join(", ");
        let establish_snapshot = format!(
            "SELECT {} FROM {} ORDER BY {} LIMIT 1",
            q(&self.primary_keys[0]),
            self.table_ref,
            key_order
        );
        sqlx::Executor::fetch(&mut self.conn, establish_snapshot.as_str())
            .try_next()
            .await
            .map_err(|error| format!("建立 SQLite 只读快照失败: {error}"))?;

        let pragma = format!(
            "PRAGMA {}.table_xinfo({})",
            q(&self.schema),
            sql_literal(&self.table)
        );
        let rows = sqlx::query(&pragma)
            .fetch_all(&mut self.conn)
            .await
            .map_err(|error| format!("读取 SQLite 表结构失败: {error}"))?;
        if rows.is_empty() {
            return Err("对比表不存在或无权读取元数据".into());
        }

        let primary_count = rows
            .iter()
            .filter(|row| row.try_get::<i64, _>("pk").unwrap_or(0) > 0)
            .count();
        let integer_rowid_pk = primary_count == 1
            && rows.iter().any(|row| {
                row.try_get::<i64, _>("pk").unwrap_or(0) == 1
                    && row
                        .try_get::<String, _>("type")
                        .unwrap_or_default()
                        .trim()
                        .eq_ignore_ascii_case("INTEGER")
            });

        let mut actual_keys = Vec::new();
        let mut signature = Vec::with_capacity(rows.len());
        let mut projection = Vec::with_capacity(rows.len());
        let mut expected_columns = Vec::with_capacity(rows.len());
        for row in rows {
            let name: String = row.try_get("name").map_err(|error| error.to_string())?;
            let kind: String = row.try_get::<String, _>("type").unwrap_or_default();
            let notnull: i64 = row.try_get("notnull").map_err(|error| error.to_string())?;
            let pk: i64 = row.try_get("pk").map_err(|error| error.to_string())?;
            let hidden: i64 = row.try_get("hidden").unwrap_or(0);
            if hidden == 1 {
                return Err(format!(
                    "SQLite 表包含 SELECT * 不可见隐藏列 {name}，已拒绝对比"
                ));
            }
            let primary = pk > 0;
            if primary {
                actual_keys.push(name.clone());
            }
            let nullable = notnull == 0 && !(integer_rowid_pk && primary);
            if self.primary_keys.contains(&name) {
                validate_key_kind(&kind, nullable, primary)?;
            }
            let column = q(&name);
            projection.push(format!("CAST({column} AS TEXT) AS {column}"));
            expected_columns.push(name.clone());
            signature.push((
                name,
                kind.clone(),
                format!(
                    "{kind}|{}|{}",
                    if nullable { "YES" } else { "NO" },
                    if primary { "PRI" } else { "" }
                ),
                String::new(),
                String::new(),
            ));
        }
        validate_primary_keys(&self.primary_keys, actual_keys)?;
        self.expected_columns = Some(expected_columns);
        self.projection = Some(projection.join(", "));

        Ok(signature)
    }

    async fn next_chunk(&mut self, cursor: Option<&[Option<String>]>) -> Result<RowBatch, String> {
        let order = self
            .primary_keys
            .iter()
            .map(|key| q(key))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = build_chunk_sql(
            &self.table_ref,
            self.projection
                .as_deref()
                .ok_or("SQLite 对比策略尚未预检")?,
            &self.primary_keys,
            &order,
            cursor,
        )?;
        let (columns, rows) = fetch_rows(&mut self.conn, &sql).await?;
        if !rows.is_empty() && self.expected_columns.as_deref() != Some(columns.as_slice()) {
            return Err(
                "SQLite 对比扫描列与快照预检列不一致，可能存在并发结构变更；已拒绝生成结果".into(),
            );
        }
        Ok(RowBatch { columns, rows })
    }

    async fn finish(&mut self, commit: bool) -> Result<(), String> {
        if !self.transaction_started {
            return Ok(());
        }
        let sql = if commit { "COMMIT" } else { "ROLLBACK" };
        super::strategy::finish_started_transaction(&mut self.transaction_started, || async {
            sqlx::Executor::execute(&mut self.conn, sql)
                .await
                .map(|_| ())
                .map_err(|error| format!("结束 SQLite 对比快照失败: {error}"))
        })
        .await
    }
}

fn build_chunk_sql(
    table: &str,
    projection: &str,
    keys: &[String],
    order: &str,
    cursor: Option<&[Option<String>]>,
) -> Result<String, String> {
    let predicate = if let Some(values) = cursor {
        if values.len() != keys.len() {
            return Err("主键游标字段数量不一致".into());
        }
        let key_sql = keys.iter().map(|key| q(key)).collect::<Vec<_>>();
        let key_values = values
            .iter()
            .map(|value| {
                value
                    .as_deref()
                    .ok_or("主键游标不能为 NULL")?
                    .parse::<i128>()
                    .map(|value| value.to_string())
                    .map_err(|_| "主键游标不是有效整数")
            })
            .collect::<Result<Vec<_>, _>>()?;
        if keys.len() == 1 {
            format!(" WHERE {} > {}", key_sql[0], key_values[0])
        } else {
            format!(
                " WHERE ({}) > ({})",
                key_sql.join(", "),
                key_values.join(", ")
            )
        }
    } else {
        String::new()
    };
    Ok(format!(
        "SELECT {projection} FROM {table}{predicate} ORDER BY {order} LIMIT {CHUNK}"
    ))
}

async fn fetch_rows(
    conn: &mut sqlx::sqlite::SqliteConnection,
    sql: &str,
) -> Result<(Vec<String>, Vec<Vec<Option<String>>>), String> {
    use futures::TryStreamExt;
    use sqlx::{Column, Row, ValueRef};

    let mut stream = sqlx::Executor::fetch(&mut *conn, sql);
    let mut columns = Vec::new();
    let mut rows = Vec::new();
    let mut budget = super::super::query_result_budget::ResultBudget::default();
    while let Some(row) = stream.try_next().await.map_err(|error| error.to_string())? {
        if columns.is_empty() {
            columns = row
                .columns()
                .iter()
                .map(|column| column.name().to_owned())
                .collect();
        }
        budget.start_row()?;
        let mut values = Vec::with_capacity(columns.len());
        for index in 0..columns.len() {
            let raw = row.try_get_raw(index).map_err(|error| error.to_string())?;
            let value = if raw.is_null() {
                None
            } else {
                Some(row.try_get::<String, _>(index).map_err(|error| {
                    format!("SQLite 字段 {} 无法无损解码: {error}", columns[index])
                })?)
            };
            budget.cell(value.as_deref())?;
            values.push(value);
        }
        rows.push(values);
    }
    Ok((columns, rows))
}

fn q(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn sql_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn validate_primary_keys(keys: &[String], mut actual: Vec<String>) -> Result<(), String> {
    actual.sort();
    let mut expected = keys.to_vec();
    expected.sort();
    if keys.is_empty()
        || expected != actual
        || expected
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != expected.len()
    {
        return Err("必须选择完整主键，不能使用重复或非唯一列".into());
    }
    Ok(())
}

fn validate_key_kind(kind: &str, nullable: bool, primary: bool) -> Result<(), String> {
    let integer = matches!(
        kind.trim().to_ascii_lowercase().as_str(),
        "tinyint"
            | "smallint"
            | "mediumint"
            | "int"
            | "bigint"
            | "integer"
            | "int2"
            | "int4"
            | "int8"
    );
    if nullable || !primary || !integer {
        return Err(
            "精确对比当前要求完整、非空的整数主键；不支持猜测字符串排序、浮点或小数主键".into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(path: &std::path::Path) -> ConnConfig {
        ConnConfig {
            id: uuid::Uuid::new_v4().to_string(),
            name: "SQLite diff test".into(),
            conn_type: ConnType::Sqlite,
            host: None,
            port: None,
            username: None,
            database: None,
            file_path: Some(path.to_string_lossy().into_owned()),
            ssh_key_path: None,
            use_ssl: false,
            created_at: 0,
            updated_at: 0,
            color: None,
            extra_json: None,
            read_only: Some(false),
            env_label: None,
        }
    }

    #[test]
    fn sqlite_keyset_sql_uses_numeric_tuple_cursor_and_quoted_names() {
        let sql = build_chunk_sql(
            "\"odd\"\"table\"",
            "\"id\"",
            &["first key".into(), "id".into()],
            "\"first key\", \"id\"",
            Some(&[Some("2".into()), Some("10".into())]),
        )
        .unwrap();
        assert!(sql.contains("(\"first key\", \"id\") > (2, 10)"));
        assert!(sql.contains("LIMIT 2000"));
        for cursor in [
            vec![None],
            vec![Some("1 OR 1=1".into())],
            vec![Some("1.2".into())],
        ] {
            assert!(build_chunk_sql("t", "id", &["id".into()], "id", Some(&cursor)).is_err());
        }
    }

    #[test]
    fn sqlite_identifier_and_literal_quoting_are_independent() {
        assert_eq!(q("a\"b"), "\"a\"\"b\"");
        assert_eq!(sql_literal("a'b"), "'a''b'");
    }

    #[test]
    fn sqlite_primary_key_requires_exact_non_nullable_integer_key_set() {
        assert!(validate_key_kind("INTEGER", false, true).is_ok());
        assert!(validate_key_kind("TEXT", false, true).is_err());
        assert!(validate_key_kind("INTEGER", true, true).is_err());
        assert!(validate_primary_keys(&["id".into()], vec!["id".into()]).is_ok());
        assert!(validate_primary_keys(&["id".into()], vec!["id".into(), "other".into()]).is_err());
    }

    #[tokio::test]
    async fn sqlite_strategy_compares_real_snapshots_and_preserves_storage_classes() {
        use sqlx::Executor;

        let source_path =
            std::env::temp_dir().join(format!("dbterm-diff-src-{}.sqlite", uuid::Uuid::new_v4()));
        let target_path =
            std::env::temp_dir().join(format!("dbterm-diff-dst-{}.sqlite", uuid::Uuid::new_v4()));
        for (path, rows) in [
            (&source_path, "(1,NULL),(2,'same'),(3,X'4142'),(4,1)"),
            (&target_path, "(1,''),(2,'same'),(3,X'4143'),(4,'1')"),
        ] {
            let mut conn = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
                .connect()
                .await
                .unwrap();
            conn.execute("CREATE TABLE items(id INTEGER PRIMARY KEY, value)")
                .await
                .unwrap();
            conn.execute(format!("INSERT INTO items VALUES {rows}").as_str())
                .await
                .unwrap();
        }

        let mut source = open(
            &config(&source_path),
            None,
            TableTarget {
                schema: "main".into(),
                table: "items".into(),
                primary_keys: vec!["id".into()],
            },
        )
        .await
        .unwrap();
        let mut target = open(
            &config(&target_path),
            None,
            TableTarget {
                schema: "main".into(),
                table: "items".into(),
                primary_keys: vec!["id".into()],
            },
        )
        .await
        .unwrap();
        let result =
            super::super::scan_strategies(&mut *source, &mut *target, &["id".into()], |_| {}).await;
        drop((source, target));
        let _ = std::fs::remove_file(source_path);
        let _ = std::fs::remove_file(target_path);

        let result = result.unwrap();
        assert_eq!(result.total_mismatch, 2);
        assert_eq!(result.samples_mismatch[0].src["value"], None);
        assert_eq!(result.samples_mismatch[0].dst["value"].as_deref(), Some(""));
        assert_eq!(
            result.samples_mismatch[1].src["value"].as_deref(),
            Some("AB")
        );
        assert_eq!(
            result.samples_mismatch[1].dst["value"].as_deref(),
            Some("AC")
        );
        assert!(!result.column_encodings.contains_key("value"));
        assert_eq!(result.samples_mismatch.len(), 2);
    }
}
