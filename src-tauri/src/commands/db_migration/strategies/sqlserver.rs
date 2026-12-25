use super::super::super::*;

pub(in crate::commands::db_extra) async fn cleanup_created_target(
    id: &str,
    config: &ConnConfig,
    password: Option<&str>,
    target_ref: &str,
    ss_pool: &SsPool,
    registry: &DriverRegistry,
) -> Option<String> {
    let _ = (password, registry);
    run_query(id, config, &format!("DROP TABLE {target_ref}"), ss_pool)
        .await
        .err()
}

pub(in crate::commands::db_extra) async fn run_query(
    id: &str,
    config: &ConnConfig,
    sql: &str,
    ss_pool: &SsPool,
) -> Result<crate::models::QueryResult, String> {
    dispatch_ss_query(id, config, sql, ss_pool).await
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
    let columns = dispatch_ss_columns(id, config, schema, table, ss_pool).await?;
    let names = columns.iter().map(|column| column.name.clone()).collect();
    let types = columns
        .iter()
        .map(|column| column.data_type.clone())
        .collect();
    let sql = buffered_select_sql(schema, table, selected_columns, where_sql, row_limit);
    let _ = (password, registry);
    let result = run_query(id, config, &sql, ss_pool)
        .await
        .map_err(|error| format!("读取源数据失败: {error}"))?;
    Ok((result.columns, result.rows, names, types))
}

pub(in crate::commands::db_extra) fn quote_identifier(value: &str) -> String {
    format!("[{}]", value.replace(']', "]]"))
}

pub(in crate::commands::db_extra) fn table_ref(schema: &str, table: &str) -> String {
    if schema.is_empty() {
        format!("dbo.{}", quote_identifier(table))
    } else {
        format!(
            "{}.dbo.{}",
            quote_identifier(schema),
            quote_identifier(table)
        )
    }
}

pub(in crate::commands::db_extra) fn table_exists_sql(schema: &str, table: &str) -> String {
    let prefix = if schema.is_empty() {
        String::new()
    } else {
        format!("[{}].", schema.replace(']', "]]"))
    };
    format!("SELECT 1 FROM {prefix}INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA='dbo' AND TABLE_NAME='{}'", table.replace('\'', "''"))
}

pub(in crate::commands::db_extra) async fn target_table_exists(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    table: &str,
    ss_pool: &SsPool,
) -> Result<bool, String> {
    let result = run_query(id, config, &table_exists_sql(schema, table), ss_pool).await?;
    Ok(!result.rows.is_empty())
}

pub(in crate::commands::db_extra) fn select_parts(row_limit: u64) -> (String, String) {
    if row_limit == 0 {
        (String::new(), String::new())
    } else {
        (format!("TOP {row_limit} "), String::new())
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
        "EXEC sp_rename '{}', '{}'",
        target_ref.replace('\'', "''"),
        backup_table.replace('\'', "''")
    )
}

pub(in crate::commands::db_extra) fn restore_backup_sql(
    backup_ref: &str,
    target_table: &str,
) -> String {
    format!(
        "EXEC sp_rename '{}', '{}'",
        backup_ref.replace('\'', "''"),
        target_table.replace('\'', "''")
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
    src_id: &str,
    src_config: &ConnConfig,
    source_database: &str,
    source_table: &str,
    dst_config: &ConnConfig,
    dst_password: Option<&str>,
    target_database: &str,
    target_table: &str,
    dst_id: &str,
    ss_pool: &SsPool,
    registry: &DriverRegistry,
) -> Result<(), String> {
    if source_database.is_empty() || target_database.is_empty() {
        return Err("SQL Server 跨连接迁移必须明确源数据库和目标数据库".into());
    }
    let raw = crate::commands::sqlserver::dispatch_ss_ddl_in_schema(
        src_id,
        src_config,
        source_database,
        source_table,
        None,
        ss_pool,
    )
    .await?;
    let ddl = rewrite_table_ddl(
        &raw,
        source_database,
        source_table,
        target_database,
        target_table,
    )?;
    let _ = (dst_password, registry);
    run_query(dst_id, dst_config, &ddl, ss_pool)
        .await
        .map_err(|e| format!("按源表定义创建 SQL Server 目标表失败: {e}"))?;
    Ok(())
}

pub fn rewrite_table_ddl(
    raw: &str,
    src_schema: &str,
    src_table: &str,
    dst_schema: &str,
    dst_table: &str,
) -> Result<String, String> {
    let q = |value: &str| format!("[{}]", value.replace(']', "]]"));
    let source_candidates = [
        format!("{}.{}.{}", q(src_schema), q("dbo"), q(src_table)),
        format!("{}.{}", q("dbo"), q(src_table)),
        q(src_table),
    ];
    let target = format!("{}.{}.{}", q(dst_schema), q("dbo"), q(dst_table));
    let create_pos = raw
        .to_ascii_uppercase()
        .find("CREATE TABLE")
        .ok_or("SQL Server 源表 DDL 缺少 CREATE TABLE，已拒绝改写")?;
    let name_start = create_pos + "CREATE TABLE".len();
    let tail = &raw[name_start..];
    let leading = tail.len() - tail.trim_start().len();
    let name_start = name_start + leading;
    let source = source_candidates
        .iter()
        .find(|candidate| raw[name_start..].starts_with(candidate.as_str()))
        .ok_or("SQL Server 源表 DDL 中的表名与所选表不一致，已拒绝改写")?;
    let mut out = raw.to_string();
    out.replace_range(name_start..name_start + source.len(), &target);
    // Post-data indexes and constraints refer to the source object. Replace
    // only exact identifier chains, never bare words inside expressions.
    out = out.replace(source, &target);
    for candidate in source_candidates
        .iter()
        .filter(|candidate| candidate.as_str() != source.as_str())
    {
        out = out.replace(candidate, &target);
    }
    Ok(out)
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
        id: &str,
        config: &ConnConfig,
        _password: Option<&str>,
        schema: &str,
        table: &str,
        ss_pool: &SsPool,
        _registry: &DriverRegistry,
    ) -> Result<Vec<ColumnInfo>, String> {
        dispatch_ss_columns(id, config, schema, table, ss_pool).await
    }

    async fn run_query(
        &self,
        id: &str,
        config: &ConnConfig,
        _password: Option<&str>,
        sql: &str,
        ss_pool: &SsPool,
        _registry: &DriverRegistry,
    ) -> Result<crate::models::QueryResult, String> {
        run_query(id, config, sql, ss_pool).await
    }

    async fn create_target_from_source(
        &self,
        src_id: &str,
        src_config: &ConnConfig,
        _src_password: Option<&str>,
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
            src_id,
            src_config,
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
        cleanup_created_target(id, config, password, target_ref, ss_pool, registry).await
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
    fn sqlserver_migration_sql_helpers_are_byte_exact() {
        assert_eq!(quote_identifier("a]b"), "[a]]b]");
        assert_eq!(table_ref("", "orders"), "dbo.[orders]");
        assert_eq!(table_ref("sales]db", "orders"), "[sales]]db].dbo.[orders]");
        assert_eq!(table_exists_sql("", "o'rders"), "SELECT 1 FROM INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA='dbo' AND TABLE_NAME='o''rders'");
        assert_eq!(table_exists_sql("sales]db", "orders"), "SELECT 1 FROM [sales]]db].INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA='dbo' AND TABLE_NAME='orders'");
        assert_eq!(select_parts(0), (String::new(), String::new()));
        assert_eq!(select_parts(5), ("TOP 5 ".into(), String::new()));
        assert_eq!(
            buffered_select_sql(
                "Sales",
                "orders",
                Some(&["id".into(), "display name".into()]),
                " WHERE id > 2",
                5,
            ),
            "SELECT TOP 5 [id], [display name] FROM [Sales].dbo.[orders] WHERE id > 2"
        );
        assert_eq!(
            rename_backup_sql("[Sales].dbo.[orders]", "backup"),
            "EXEC sp_rename '[Sales].dbo.[orders]', 'backup'"
        );
        assert_eq!(
            restore_backup_sql("[Sales].dbo.[backup]", "orders"),
            "EXEC sp_rename '[Sales].dbo.[backup]', 'orders'"
        );
        assert_eq!(migration_insert_value(None, false), "NULL");
        assert_eq!(migration_insert_value(Some("001"), true), "001");
        assert_eq!(
            migration_insert_value(Some("O'Reilly"), false),
            "'O''Reilly'"
        );
        assert!(is_numeric_type("BIGINT"));
        assert!(is_numeric_type("BIT"));
        assert!(!is_numeric_type("NVARCHAR(40)"));
    }
}
