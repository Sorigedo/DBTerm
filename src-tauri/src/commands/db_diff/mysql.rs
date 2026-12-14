use std::collections::HashSet;

use sqlx::{mysql::MySqlConnection, Row};

use super::strategy::{ColumnSignature, DataDiffStrategy, RowBatch, TableTarget};

const CHUNK: u64 = 2_000;

struct MysqlStrategy {
    conn: MySqlConnection,
    _tunnel: Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    target: TableTarget,
    projection: Option<String>,
}

pub(super) async fn open(
    config: &crate::models::ConnConfig,
    password: Option<&str>,
    target: TableTarget,
) -> Result<Box<dyn DataDiffStrategy>, String> {
    if !matches!(
        &config.conn_type,
        crate::models::ConnType::Mysql
            | crate::models::ConnType::Mariadb
            | crate::models::ConnType::Tidb
            | crate::models::ConnType::OceanBase
    ) {
        return Err("MySQL 策略收到不匹配的数据库类型".into());
    }
    let mut read_config = config.clone();
    read_config.read_only = Some(true);
    let (conn, tunnel) = super::super::query::mysql_connect(&read_config, password).await?;
    Ok(Box::new(MysqlStrategy {
        conn,
        _tunnel: tunnel,
        target,
        projection: None,
    }))
}

fn quote(identifier: &str) -> String {
    format!("`{}`", identifier.replace('`', "``"))
}

fn build_chunk_sql(
    target: &TableTarget,
    cursor: Option<&[Option<String>]>,
) -> Result<String, String> {
    if target.primary_keys.is_empty() {
        return Err("主键列不能为空".into());
    }
    let table = format!("{}.{}", quote(&target.schema), quote(&target.table));
    let keys = target
        .primary_keys
        .iter()
        .map(|key| quote(key))
        .collect::<Vec<_>>();
    let order = keys.join(", ");
    let predicate = match cursor {
        None => String::new(),
        Some(values) => {
            if values.len() != keys.len() {
                return Err("主键游标字段数量不一致".into());
            }
            let values = values
                .iter()
                .map(|value| {
                    value
                        .as_deref()
                        .ok_or("主键游标不能为 NULL")
                        .and_then(|value| value.parse::<i128>().map_err(|_| "主键游标不是有效整数"))
                        .map(|value| value.to_string())
                        .map_err(str::to_string)
                })
                .collect::<Result<Vec<_>, _>>()?;
            if keys.len() == 1 {
                format!(" WHERE {} > {}", keys[0], values[0])
            } else {
                format!(" WHERE ({}) > ({})", keys.join(", "), values.join(", "))
            }
        }
    };
    Ok(format!(
        "SELECT {} FROM {table}{predicate} ORDER BY {order} LIMIT {CHUNK}",
        "*"
    ))
}

async fn fetch_rows(conn: &mut MySqlConnection, sql: &str) -> Result<RowBatch, String> {
    use futures::TryStreamExt;
    use sqlx::{Column, TypeInfo, ValueRef};

    let mut stream = sqlx::Executor::fetch(&mut *conn, sql);
    let mut columns = Vec::new();
    let mut rows = Vec::new();
    let mut budget = super::super::query_result_budget::ResultBudget::default();
    while let Some(row) = stream
        .try_next()
        .await
        .map_err(|e| format!("查询失败: {e}"))?
    {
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
            let kind = row.column(index).type_info().name().to_ascii_uppercase();
            let value = if matches!(
                kind.as_str(),
                "BINARY"
                    | "VARBINARY"
                    | "BLOB"
                    | "TINYBLOB"
                    | "MEDIUMBLOB"
                    | "LONGBLOB"
                    | "BIT"
                    | "GEOMETRY"
            ) {
                let raw = row.try_get_raw(index).map_err(|e| e.to_string())?;
                if raw.is_null() {
                    None
                } else {
                    Some(format!(
                        "0x{}",
                        hex::encode(
                            row.try_get_unchecked::<Vec<u8>, _>(index)
                                .map_err(|e| e.to_string())?
                        )
                    ))
                }
            } else {
                match row.try_get_unchecked::<String, _>(index) {
                    Ok(text) => Some(text),
                    Err(_) if row.try_get_raw(index).map_err(|e| e.to_string())?.is_null() => None,
                    Err(error) => {
                        return Err(format!(
                            "字段 {} 不是可无损解码的文本，已停止对比: {error}",
                            columns[index]
                        ))
                    }
                }
            };
            budget.cell(value.as_deref())?;
            values.push(value);
        }
        rows.push(values);
    }
    Ok(RowBatch { columns, rows })
}

#[async_trait::async_trait]
impl DataDiffStrategy for MysqlStrategy {
    async fn prepare(&mut self) -> Result<Vec<ColumnSignature>, String> {
        let schema = &self.target.schema;
        let table = &self.target.table;
        let keys = &self.target.primary_keys;
        sqlx::Executor::execute(&mut self.conn, "SET NAMES utf8mb4")
            .await
            .map_err(|e| format!("设置无损对比字符集失败: {e}"))?;
        sqlx::Executor::execute(
            &mut self.conn,
            "SET SESSION lock_wait_timeout=30, SESSION innodb_lock_wait_timeout=30",
        )
        .await
        .map_err(|e| format!("设置对比锁等待上限失败: {e}"))?;
        sqlx::Executor::execute(&mut self.conn, "SET SESSION time_zone = '+00:00'")
            .await
            .map_err(|e| e.to_string())?;
        sqlx::Executor::execute(
            &mut self.conn,
            "SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ",
        )
        .await
        .map_err(|e| e.to_string())?;
        sqlx::Executor::execute(
            &mut self.conn,
            "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY",
        )
        .await
        .map_err(|e| e.to_string())?;

        let target = format!("{}.{}", quote(schema), quote(table));
        sqlx::Executor::execute(
            &mut self.conn,
            format!("SELECT * FROM {target} LIMIT 0").as_str(),
        )
        .await
        .map_err(|e| format!("读取对比表失败: {e}"))?;
        let metadata = sqlx::query("SELECT CAST(COLUMN_NAME AS CHAR) AS COLUMN_NAME, CAST(DATA_TYPE AS CHAR) AS DATA_TYPE, CAST(COLUMN_TYPE AS CHAR) AS COLUMN_TYPE, CAST(IS_NULLABLE AS CHAR) AS IS_NULLABLE, CAST(COLUMN_KEY AS CHAR) AS COLUMN_KEY, CAST(EXTRA AS CHAR) AS EXTRA, CAST(COALESCE(COLLATION_NAME,'') AS CHAR) AS collation_name FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? ORDER BY ORDINAL_POSITION")
            .bind(schema).bind(table).fetch_all(&mut self.conn).await.map_err(|e| e.to_string())?;
        if metadata.is_empty() {
            return Err("对比表不存在或无权读取元数据".into());
        }
        let mut actual_keys = Vec::new();
        let mut signature = Vec::with_capacity(metadata.len());
        let mut projection = Vec::with_capacity(metadata.len());
        for row in metadata {
            let name: String = row.try_get("COLUMN_NAME").map_err(|e| e.to_string())?;
            let kind: String = row.try_get("DATA_TYPE").map_err(|e| e.to_string())?;
            let full: String = row.try_get("COLUMN_TYPE").map_err(|e| e.to_string())?;
            let extra: String = row.try_get("EXTRA").map_err(|e| e.to_string())?;
            let nullable: String = row.try_get("IS_NULLABLE").map_err(|e| e.to_string())?;
            let primary = row
                .try_get::<String, _>("COLUMN_KEY")
                .map_err(|e| e.to_string())?
                == "PRI";
            if extra.to_ascii_uppercase().contains("INVISIBLE") {
                return Err("存在不可见列，无法保证完整字段扫描，已拒绝对比".into());
            }
            if primary {
                actual_keys.push(name.clone());
            }
            if keys.contains(&name) {
                validate_key_kind(&kind, nullable != "NO", primary)?;
            }
            let collation: String = row.try_get("collation_name").map_err(|e| e.to_string())?;
            signature.push((
                name.clone(),
                kind.clone(),
                format!("{full}|{nullable}|{extra}"),
                collation,
                String::new(),
            ));
            let quoted = quote(&name);
            projection.push(match kind.as_str() {
                "float" => format!("CAST({quoted} AS DOUBLE) AS {quoted}"),
                "set" | "enum" => format!("CAST({quoted} AS UNSIGNED) AS {quoted}"),
                _ => quoted,
            });
        }
        actual_keys.sort();
        let mut expected = keys.clone();
        expected.sort();
        if expected != actual_keys
            || expected.iter().collect::<HashSet<_>>().len() != expected.len()
        {
            return Err("必须选择完整主键，不能使用重复或非唯一列".into());
        }
        let engine: Option<String> = sqlx::query_scalar("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND TABLE_TYPE='BASE TABLE'")
            .bind(schema).bind(table).fetch_optional(&mut self.conn).await.map_err(|e| e.to_string())?.flatten();
        if engine.as_deref() != Some("InnoDB") {
            return Err("精确对比要求 InnoDB 基础表的一致性快照".into());
        }
        if projection.is_empty() {
            return Err("无法读取完整字段投影，已停止对比".into());
        }
        self.projection = Some(projection.join(", "));
        Ok(signature)
    }

    async fn next_chunk(&mut self, cursor: Option<&[Option<String>]>) -> Result<RowBatch, String> {
        let mut sql = build_chunk_sql(&self.target, cursor)?;
        sql = sql.replacen(
            "SELECT *",
            &format!(
                "SELECT {}",
                self.projection.as_deref().ok_or("MySQL 策略尚未预检")?
            ),
            1,
        );
        let batch = fetch_rows(&mut self.conn, &sql).await?;
        if !batch.rows.is_empty() {
            super::validate_chunk_keys(
                &batch.columns,
                &batch.rows,
                &self.target.primary_keys,
                cursor,
            )?;
        }
        Ok(batch)
    }

    async fn finish(&mut self, commit: bool) -> Result<(), String> {
        let sql = if commit { "COMMIT" } else { "ROLLBACK" };
        sqlx::Executor::execute(&mut self.conn, sql)
            .await
            .map(|_| ())
            .map_err(|e| format!("结束 MySQL 对比快照失败: {e}"))
    }
}

fn validate_key_kind(kind: &str, nullable: bool, primary: bool) -> Result<(), String> {
    let integer = matches!(
        kind.to_ascii_lowercase().as_str(),
        "tinyint" | "smallint" | "mediumint" | "int" | "bigint"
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
    use super::{build_chunk_sql, quote};
    use crate::commands::db_diff::strategy::TableTarget;

    #[test]
    fn mysql_strategy_quotes_identifiers_and_builds_integer_keyset_pages() {
        let target = TableTarget {
            schema: "db`name".into(),
            table: "orders".into(),
            primary_keys: vec!["tenant id".into(), "id".into()],
        };
        let sql = build_chunk_sql(&target, Some(&[Some("2".into()), Some("10".into())])).unwrap();
        assert!(sql.contains("`db``name`.`orders`"));
        assert!(sql.contains("(`tenant id`, `id`) > (2, 10)"));
        assert!(sql.ends_with("ORDER BY `tenant id`, `id` LIMIT 2000"));
        assert_eq!(quote("a`b"), "`a``b`");
    }

    #[test]
    fn mysql_strategy_rejects_invalid_or_partial_cursors() {
        let target = TableTarget {
            schema: "db".into(),
            table: "t".into(),
            primary_keys: vec!["id".into()],
        };
        assert!(build_chunk_sql(&target, Some(&[None])).is_err());
        assert!(build_chunk_sql(&target, Some(&[Some("1 OR 1=1".into())])).is_err());
        assert!(build_chunk_sql(&target, Some(&[])).is_err());
    }
}
