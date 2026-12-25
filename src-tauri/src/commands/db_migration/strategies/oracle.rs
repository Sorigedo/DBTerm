use super::super::super::*;

pub(in crate::commands::db_extra) async fn cleanup_created_target(
    config: &ConnConfig,
    password: Option<&str>,
    id: &str,
    target_ref: &str,
    ss_pool: &SsPool,
    registry: &DriverRegistry,
) -> Option<String> {
    let _ = (id, ss_pool);
    run_query(
        config,
        password,
        &format!("DROP TABLE {target_ref}"),
        registry,
    )
    .await
    .err()
}

pub(in crate::commands::db_extra) async fn run_query(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
    registry: &DriverRegistry,
) -> Result<crate::models::QueryResult, String> {
    crate::commands::oracle::execute_query_impl(
        config.clone(),
        sql.to_string(),
        password.map(str::to_string),
        registry,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(in crate::commands::db_extra) async fn read_buffered_source(
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    selected_columns: Option<&[String]>,
    where_sql: &str,
    row_limit: u64,
    ss_pool: &SsPool,
    registry: &DriverRegistry,
) -> Result<
    (
        Vec<String>,
        Vec<Vec<Option<String>>>,
        Vec<String>,
        Vec<String>,
    ),
    String,
> {
    let columns = crate::commands::oracle::table_columns_impl(
        config.clone(),
        schema.to_string(),
        table.to_string(),
        password.map(str::to_string),
        registry,
    )
    .await?;
    let names = columns.iter().map(|column| column.name.clone()).collect();
    let types = columns
        .iter()
        .map(|column| column.data_type.clone())
        .collect();
    let sql = buffered_select_sql(schema, table, selected_columns, where_sql, row_limit);
    let _ = (id, ss_pool);
    let result = run_query(config, password, &sql, registry)
        .await
        .map_err(|error| format!("读取源数据失败: {error}"))?;
    Ok((result.columns, result.rows, names, types))
}

pub(in crate::commands::db_extra) fn quote_identifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

pub(in crate::commands::db_extra) fn table_ref(schema: &str, table: &str) -> String {
    if schema.is_empty() {
        quote_identifier(table)
    } else {
        format!("{}.{}", quote_identifier(schema), quote_identifier(table))
    }
}

pub(in crate::commands::db_extra) fn table_exists_sql(schema: &str, table: &str) -> String {
    format!(
        "SELECT 1 FROM all_tables WHERE owner='{}' AND table_name='{}'",
        schema.to_uppercase().replace('\'', "''"),
        table.to_uppercase().replace('\'', "''")
    )
}

pub(in crate::commands::db_extra) async fn target_table_exists(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    registry: &DriverRegistry,
) -> Result<bool, String> {
    let result = run_query(config, password, &table_exists_sql(schema, table), registry).await?;
    Ok(!result.rows.is_empty())
}

pub(in crate::commands::db_extra) fn select_parts(row_limit: u64) -> (String, String) {
    if row_limit == 0 {
        (String::new(), String::new())
    } else {
        (String::new(), format!(" FETCH FIRST {row_limit} ROWS ONLY"))
    }
}

fn buffered_select_sql(
    schema: &str,
    table: &str,
    selected_columns: Option<&[String]>,
    where_sql: &str,
    row_limit: u64,
) -> String {
    let (prefix, suffix) = select_parts(row_limit);
    let source = table_ref(schema, table);
    let projection = selected_columns
        .map(|columns| {
            columns
                .iter()
                .map(|column| quote_identifier(column))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_else(|| "*".to_string());
    format!("SELECT {prefix}{projection} FROM {source}{where_sql}{suffix}")
}

pub(in crate::commands::db_extra) fn rename_backup_sql(
    target_ref: &str,
    backup_table: &str,
) -> String {
    format!(
        "ALTER TABLE {target_ref} RENAME TO {}",
        quote_identifier(backup_table)
    )
}

pub(in crate::commands::db_extra) fn restore_backup_sql(
    backup_ref: &str,
    target_table: &str,
) -> String {
    format!(
        "ALTER TABLE {backup_ref} RENAME TO {}",
        quote_identifier(target_table)
    )
}

pub(in crate::commands::db_extra) fn migration_insert_value(
    value: Option<&str>,
    numeric: bool,
) -> String {
    match value {
        None => "NULL".to_string(),
        Some(value) if numeric => value.to_string(),
        Some(value) => format!("'{}'", value.replace('\'', "''")),
    }
}

pub(in crate::commands::db_extra) fn is_numeric_type(data_type: &str) -> bool {
    let upper = data_type.to_uppercase();
    [
        "INT", "NUMBER", "DECIMAL", "NUMERIC", "FLOAT", "DOUBLE", "REAL", "BIGINT", "SMALLINT",
        "TINYINT", "MONEY", "BIT", "UINT",
    ]
    .iter()
    .any(|label| upper.contains(label))
}

#[allow(clippy::too_many_arguments)]
pub(in crate::commands::db_extra) async fn create_target_from_source(
    src_config: &ConnConfig,
    src_password: Option<&str>,
    source_schema: &str,
    source_table: &str,
    dst_config: &ConnConfig,
    dst_password: Option<&str>,
    target_schema: &str,
    target_table: &str,
    _dst_id: &str,
    ss_pool: &SsPool,
    registry: &DriverRegistry,
) -> Result<(), String> {
    if source_schema.is_empty() || target_schema.is_empty() {
        return Err("Oracle 跨连接迁移必须明确源 schema 和目标 schema".into());
    }
    let raw = crate::commands::oracle::get_table_ddl_impl(
        src_config.clone(),
        source_schema.to_string(),
        source_table.to_string(),
        src_password.map(str::to_string),
        registry,
    )
    .await?;
    let ddl = rewrite_table_ddl(
        &raw,
        source_schema,
        source_table,
        target_schema,
        target_table,
    )?;
    let _ = ss_pool;
    run_query(dst_config, dst_password, &ddl, registry)
        .await
        .map_err(|e| format!("按源表定义创建 Oracle 目标表失败: {e}"))?;
    Ok(())
}

pub fn rewrite_table_ddl(
    raw: &str,
    src_schema: &str,
    src_table: &str,
    dst_schema: &str,
    dst_table: &str,
) -> Result<String, String> {
    let src_schema = src_schema.to_uppercase();
    let src_table = src_table.to_uppercase();
    let dst_schema = dst_schema.to_uppercase();
    let dst_table = dst_table.to_uppercase();
    let source_refs = [
        format!(
            "\"{}\".\"{}\"",
            src_schema.replace('"', "\"\""),
            src_table.replace('"', "\"\"")
        ),
        format!("\"{}\"", src_table.replace('"', "\"\"")),
    ];
    let target_ref = if dst_schema.is_empty() {
        format!("\"{}\"", dst_table.replace('"', "\"\""))
    } else {
        format!(
            "\"{}\".\"{}\"",
            dst_schema.replace('"', "\"\""),
            dst_table.replace('"', "\"\"")
        )
    };
    let marker = "CREATE TABLE";
    let start = raw
        .find(marker)
        .ok_or("Oracle 源表 DDL 缺少 CREATE TABLE，已拒绝改写")?
        + marker.len();
    let rest = &raw[start..];
    let leading = rest.len() - rest.trim_start().len();
    let name_start = start + leading;
    for source_ref in source_refs {
        if raw[name_start..].starts_with(&source_ref) {
            let mut out = raw.to_string();
            out.replace_range(name_start..name_start + source_ref.len(), &target_ref);
            return Ok(out);
        }
    }
    Err("Oracle 源表 DDL 中的表名与所选表不一致，已拒绝改写".into())
}

struct SameEngine;

impl super::super::same_engine::SameEngineStrategy for SameEngine {
    fn quote_identifier(&self, value: &str) -> String {
        quote_identifier(value)
    }

    fn table_ref(&self, schema: &str, table: &str) -> String {
        table_ref(schema, table)
    }

    fn select_parts(&self, row_limit: u64) -> (String, String) {
        select_parts(row_limit)
    }

    fn table_exists_sql(&self, schema: &str, table: &str) -> String {
        table_exists_sql(schema, table)
    }

    fn rename_backup_sql(&self, target_ref: &str, _backup_ref: &str, backup_table: &str) -> String {
        rename_backup_sql(target_ref, backup_table)
    }

    fn restore_backup_sql(
        &self,
        backup_ref: &str,
        _target_ref: &str,
        target_table: &str,
    ) -> String {
        restore_backup_sql(backup_ref, target_table)
    }

    fn is_numeric_type(&self, data_type: &str) -> bool {
        is_numeric_type(data_type)
    }

    fn insert_value(&self, value: Option<&str>, numeric: bool) -> String {
        migration_insert_value(value, numeric)
    }

    async fn get_columns(
        &self,
        _id: &str,
        config: &ConnConfig,
        password: Option<&str>,
        schema: &str,
        table: &str,
        _ss_pool: &SsPool,
        registry: &DriverRegistry,
    ) -> Result<Vec<ColumnInfo>, String> {
        crate::commands::oracle::table_columns_impl(
            config.clone(),
            schema.to_string(),
            table.to_string(),
            password.map(str::to_string),
            registry,
        )
        .await
    }

    async fn run_query(
        &self,
        _id: &str,
        config: &ConnConfig,
        password: Option<&str>,
        sql: &str,
        _ss_pool: &SsPool,
        registry: &DriverRegistry,
    ) -> Result<crate::models::QueryResult, String> {
        run_query(config, password, sql, registry).await
    }

    async fn create_target_from_source(
        &self,
        _src_id: &str,
        src_config: &ConnConfig,
        src_password: Option<&str>,
        source_schema: &str,
        source_table: &str,
        dst_config: &ConnConfig,
        dst_password: Option<&str>,
        target_schema: &str,
        target_table: &str,
        dst_id: &str,
        ss_pool: &SsPool,
        registry: &DriverRegistry,
    ) -> Result<(), String> {
        create_target_from_source(
            src_config,
            src_password,
            source_schema,
            source_table,
            dst_config,
            dst_password,
            target_schema,
            target_table,
            dst_id,
            ss_pool,
            registry,
        )
        .await
    }

    async fn cleanup_created_target(
        &self,
        id: &str,
        config: &ConnConfig,
        password: Option<&str>,
        target_ref: &str,
        ss_pool: &SsPool,
        registry: &DriverRegistry,
    ) -> Option<String> {
        cleanup_created_target(config, password, id, target_ref, ss_pool, registry).await
    }
}

pub(in crate::commands::db_extra::db_migration) async fn migrate_same_engine(
    request: super::super::same_engine::SameEngineRequest<'_>,
) -> Result<MigrateResult, String> {
    super::super::same_engine::migrate(&SameEngine, request).await
}

#[cfg(test)]
mod tests {
    use super::{
        buffered_select_sql, is_numeric_type, migration_insert_value, quote_identifier,
        rename_backup_sql, restore_backup_sql, select_parts, table_exists_sql, table_ref,
    };

    #[test]
    fn oracle_migration_sql_helpers_are_byte_exact() {
        assert_eq!(quote_identifier("a\"b"), "\"a\"\"b\"");
        assert_eq!(table_ref("", "orders"), "\"orders\"");
        assert_eq!(table_ref("Sales", "orders"), "\"Sales\".\"orders\"");
        assert_eq!(
            table_exists_sql("sales", "o'rders"),
            "SELECT 1 FROM all_tables WHERE owner='SALES' AND table_name='O''RDERS'"
        );
        assert_eq!(select_parts(0), (String::new(), String::new()));
        assert_eq!(
            select_parts(5),
            (String::new(), " FETCH FIRST 5 ROWS ONLY".into())
        );
        assert_eq!(
            buffered_select_sql(
                "Sales",
                "orders",
                Some(&["id".into(), "display name".into()]),
                " WHERE id > 2",
                5,
            ),
            "SELECT \"id\", \"display name\" FROM \"Sales\".\"orders\" WHERE id > 2 FETCH FIRST 5 ROWS ONLY"
        );
        assert_eq!(
            rename_backup_sql("\"Sales\".\"orders\"", "backup"),
            "ALTER TABLE \"Sales\".\"orders\" RENAME TO \"backup\""
        );
        assert_eq!(
            restore_backup_sql("\"Sales\".\"backup\"", "orders"),
            "ALTER TABLE \"Sales\".\"backup\" RENAME TO \"orders\""
        );
        assert_eq!(migration_insert_value(None, false), "NULL");
        assert_eq!(migration_insert_value(Some("001"), true), "001");
        assert_eq!(
            migration_insert_value(Some("O'Reilly"), false),
            "'O''Reilly'"
        );
        assert!(is_numeric_type("NUMBER(10,2)"));
        assert!(is_numeric_type("BIGINT"));
        assert!(!is_numeric_type("VARCHAR2(40)"));
    }
}
