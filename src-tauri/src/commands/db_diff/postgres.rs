use super::strategy::{ColumnSignature, DataDiffStrategy, RowBatch, TableTarget};
use crate::models::{ConnConfig, ConnType};
use sqlx::{postgres::PgConnection, Column, Executor, Row, ValueRef};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy)]
pub(super) enum PgFlavor {
    Postgres,
    KingBase,
    OpenGauss,
}

impl PgFlavor {
    fn label(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::KingBase => "Kingbase",
            Self::OpenGauss => "openGauss",
        }
    }

    fn matches(self, conn_type: &ConnType) -> bool {
        matches!(
            (self, conn_type),
            (Self::Postgres, ConnType::Postgres)
                | (Self::KingBase, ConnType::KingBase)
                | (Self::OpenGauss, ConnType::OpenGauss)
        )
    }
}

pub(super) async fn open(
    config: &ConnConfig,
    password: Option<&str>,
    target: TableTarget,
    flavor: PgFlavor,
) -> Result<Box<dyn DataDiffStrategy>, String> {
    if !flavor.matches(&config.conn_type) {
        return Err(format!("{} 策略收到不匹配的连接类型", flavor.label()));
    }

    let mut read_config = config.clone();
    // pg_connect validates read-only init SQL and applies all normal TLS/tunnel settings.
    read_config.read_only = Some(true);
    let (connection, tunnel) = super::super::query::pg_connect(&read_config, password).await?;
    Ok(Box::new(PostgresStrategy {
        connection,
        _tunnel: tunnel,
        target,
        flavor,
        prepared: false,
        transaction_open: false,
        quoted_table: None,
        projection: None,
    }))
}

struct PostgresStrategy {
    connection: PgConnection,
    _tunnel: Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    target: TableTarget,
    flavor: PgFlavor,
    prepared: bool,
    transaction_open: bool,
    quoted_table: Option<String>,
    projection: Option<String>,
}

#[async_trait::async_trait]
impl DataDiffStrategy for PostgresStrategy {
    async fn prepare(&mut self) -> Result<Vec<ColumnSignature>, String> {
        if self.transaction_open {
            return Err("PostgreSQL 对比策略不能重复初始化快照".into());
        }
        for statement in [
            "SET TIME ZONE 'UTC'",
            "SET DateStyle TO ISO, YMD",
            "SET IntervalStyle TO iso_8601",
            "SET bytea_output TO hex",
            "SET extra_float_digits TO 3",
        ] {
            self.connection.execute(statement).await.map_err(|error| {
                format!("{} 设置对比输出格式失败: {error}", self.flavor.label())
            })?;
        }
        self.connection
            .execute("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await
            .map_err(|error| format!("{} 开启只读快照失败: {error}", self.flavor.label()))?;
        self.transaction_open = true;

        let schema = if self.target.schema.is_empty() {
            "public"
        } else {
            &self.target.schema
        };
        let table = quote_ident(&self.target.table);
        let rows = sqlx::query(
            "SELECT c.column_name, c.data_type, c.udt_name, c.is_nullable, \
             c.character_maximum_length, c.numeric_precision, c.numeric_scale, \
             c.datetime_precision, COALESCE(c.collation_name, '') AS collation_name, \
             CASE WHEN kcu.column_name IS NULL THEN '' ELSE 'PRI' END AS column_key \
             FROM information_schema.columns c \
             LEFT JOIN information_schema.key_column_usage kcu \
               ON kcu.table_schema = c.table_schema AND kcu.table_name = c.table_name \
              AND kcu.column_name = c.column_name \
              AND kcu.constraint_name IN (SELECT tc.constraint_name \
                    FROM information_schema.table_constraints tc \
                    WHERE tc.table_schema = c.table_schema AND tc.table_name = c.table_name \
                      AND tc.constraint_type = 'PRIMARY KEY') \
             WHERE c.table_schema = $1 AND c.table_name = $2 \
             ORDER BY c.ordinal_position",
        )
        .bind(schema)
        .bind(&self.target.table)
        .fetch_all(&mut self.connection)
        .await
        .map_err(|error| format!("{} 读取表结构失败: {error}", self.flavor.label()))?;
        if rows.is_empty() {
            return Err(format!("{} 表不存在或无权读取元数据", self.flavor.label()));
        }

        let mut actual_keys = Vec::new();
        let mut signature = Vec::with_capacity(rows.len());
        let mut projection = Vec::with_capacity(rows.len());
        for row in rows {
            let name: String = row
                .try_get("column_name")
                .map_err(|error| error.to_string())?;
            let kind: String = row
                .try_get("data_type")
                .map_err(|error| error.to_string())?;
            let udt: String = row.try_get("udt_name").map_err(|error| error.to_string())?;
            let nullable: String = row
                .try_get("is_nullable")
                .map_err(|error| error.to_string())?;
            let primary: String = row
                .try_get("column_key")
                .map_err(|error| error.to_string())?;
            let character_len: Option<i32> = row
                .try_get("character_maximum_length")
                .map_err(|error| error.to_string())?;
            let precision: Option<i32> = row
                .try_get("numeric_precision")
                .map_err(|error| error.to_string())?;
            let scale: Option<i32> = row
                .try_get("numeric_scale")
                .map_err(|error| error.to_string())?;
            let datetime_precision: Option<i32> = row
                .try_get("datetime_precision")
                .map_err(|error| error.to_string())?;
            let collation: String = row
                .try_get("collation_name")
                .map_err(|error| error.to_string())?;
            let is_primary = primary == "PRI";
            if is_primary {
                actual_keys.push(name.clone());
            }
            if self.target.primary_keys.contains(&name) {
                validate_key_kind(&kind, nullable != "NO", is_primary)?;
            }

            let quoted = quote_ident(&name);
            // A stable timezone prevents equal timestamptz values from comparing differently
            // when the source and target connections have different session defaults.
            let expression = match udt.as_str() {
                "timestamptz" => format!("to_char({quoted} AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US') AS {quoted}"),
                "money" => format!("CAST({quoted} AS NUMERIC)::TEXT AS {quoted}"),
                _ => format!("CAST({quoted} AS TEXT) AS {quoted}"),
            };
            projection.push(expression);
            let type_signature = format!(
                "{kind}|{udt}|{nullable}|{character_len:?}|{precision:?}|{scale:?}|{datetime_precision:?}|{primary}"
            );
            signature.push((name, kind, type_signature, collation, String::new()));
        }
        validate_complete_primary_key(&self.target.primary_keys, &mut actual_keys)?;
        self.quoted_table = Some(format!("{}.{}", quote_ident(schema), table));
        self.projection = Some(projection.join(", "));
        self.prepared = true;
        Ok(signature)
    }

    async fn next_chunk(&mut self, cursor: Option<&[Option<String>]>) -> Result<RowBatch, String> {
        if !self.prepared {
            return Err("PostgreSQL 对比策略尚未初始化".into());
        }
        let sql = build_chunk_sql(
            self.quoted_table.as_deref().ok_or("对比表引用未初始化")?,
            self.projection.as_deref().ok_or("对比字段投影未初始化")?,
            &self.target.primary_keys,
            cursor,
        )?;
        fetch_rows(&mut self.connection, &sql)
            .await
            .map_err(|error| format!("{} 分块读取失败: {error}", self.flavor.label()))
    }

    async fn finish(&mut self, commit: bool) -> Result<(), String> {
        if !self.transaction_open {
            return Ok(());
        }
        let sql = if commit { "COMMIT" } else { "ROLLBACK" };
        self.connection
            .execute(sql)
            .await
            .map(|_| {
                self.transaction_open = false;
            })
            .map_err(|error| format!("{} 结束对比快照失败: {error}", self.flavor.label()))
    }
}

fn quote_ident(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn build_chunk_sql(
    table: &str,
    projection: &str,
    keys: &[String],
    cursor: Option<&[Option<String>]>,
) -> Result<String, String> {
    if keys.is_empty() {
        return Err("主键列不能为空".into());
    }
    let quoted_keys = keys.iter().map(|key| quote_ident(key)).collect::<Vec<_>>();
    let order = quoted_keys.join(", ");
    let predicate = match cursor {
        None => String::new(),
        Some(values) => {
            if values.len() != keys.len() {
                return Err("主键游标字段数量不一致".into());
            }
            let numeric_values = values
                .iter()
                .map(|value| {
                    value
                        .as_deref()
                        .ok_or("主键游标不能为 NULL")?
                        .parse::<i128>()
                        .map(|number| number.to_string())
                        .map_err(|_| "主键游标不是有效整数")
                })
                .collect::<Result<Vec<_>, _>>()?;
            if keys.len() == 1 {
                format!(" WHERE {} > {}", quoted_keys[0], numeric_values[0])
            } else {
                let clauses = (0..keys.len())
                    .map(|index| {
                        let mut terms = (0..index)
                            .map(|prior| {
                                format!("{} = {}", quoted_keys[prior], numeric_values[prior])
                            })
                            .collect::<Vec<_>>();
                        terms.push(format!(
                            "{} > {}",
                            quoted_keys[index], numeric_values[index]
                        ));
                        format!("({})", terms.join(" AND "))
                    })
                    .collect::<Vec<_>>();
                format!(" WHERE {}", clauses.join(" OR "))
            }
        }
    };
    Ok(format!(
        "SELECT {projection} FROM {table}{predicate} ORDER BY {order} LIMIT 2000"
    ))
}

async fn fetch_rows(conn: &mut PgConnection, sql: &str) -> Result<RowBatch, String> {
    use futures::TryStreamExt;
    let mut stream = conn.fetch(sql);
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
            let value =
                if raw.is_null() {
                    None
                } else {
                    Some(row.try_get::<String, _>(index).map_err(|error| {
                        format!("字段 {} 不是可无损文本: {error}", columns[index])
                    })?)
                };
            budget.cell(value.as_deref())?;
            values.push(value);
        }
        rows.push(values);
    }
    Ok(RowBatch { columns, rows })
}

fn validate_key_kind(kind: &str, nullable: bool, primary: bool) -> Result<(), String> {
    if nullable || !primary || !matches!(kind, "smallint" | "integer" | "bigint") {
        return Err(
            "精确对比当前要求完整、非空的整数主键；不支持猜测字符串排序、浮点或小数主键".into(),
        );
    }
    Ok(())
}

fn validate_complete_primary_key(keys: &[String], actual: &mut Vec<String>) -> Result<(), String> {
    actual.sort();
    let mut expected = keys.to_vec();
    expected.sort();
    if expected != *actual || expected.iter().collect::<HashSet<_>>().len() != expected.len() {
        return Err("必须选择完整主键，不能使用重复或非唯一列".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_postgres_identifiers_and_builds_numeric_composite_keyset() {
        assert_eq!(quote_ident("odd\"name"), "\"odd\"\"name\"");
        let sql = build_chunk_sql(
            "\"app\".\"t\"",
            "CAST(\"a\" AS TEXT) AS \"a\", CAST(\"b\" AS TEXT) AS \"b\"",
            &["a".into(), "b".into()],
            Some(&[Some("-2".into()), Some("18446744073709551615".into())]),
        )
        .unwrap();
        assert!(sql.contains("(\"a\" > -2) OR (\"a\" = -2 AND \"b\" > 18446744073709551615)"));
        assert!(sql.ends_with("ORDER BY \"a\", \"b\" LIMIT 2000"));
    }

    #[test]
    fn rejects_invalid_postgres_cursors_and_unsupported_keys() {
        for cursor in [
            vec![None],
            vec![Some("1 OR 1=1".into())],
            vec![Some("1.2".into())],
            vec![Some("170141183460469231731687303715884105728".into())],
        ] {
            assert!(build_chunk_sql("\"t\"", "*", &["id".into()], Some(&cursor)).is_err());
        }
        assert!(validate_key_kind("text", false, true).is_err());
        assert!(validate_key_kind("bigint", true, true).is_err());
        assert!(validate_key_kind("bigint", false, false).is_err());
        assert!(validate_key_kind("bigint", false, true).is_ok());
    }

    #[test]
    fn rejects_incomplete_or_duplicate_postgres_primary_keys() {
        assert!(
            validate_complete_primary_key(&["a".into()], &mut vec!["a".into(), "b".into()])
                .is_err()
        );
        assert!(
            validate_complete_primary_key(&["a".into(), "a".into()], &mut vec!["a".into()])
                .is_err()
        );
        assert!(validate_complete_primary_key(
            &["a".into(), "b".into()],
            &mut vec!["b".into(), "a".into()]
        )
        .is_ok());
    }
}
