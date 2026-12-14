use super::super::super::*;

pub(in crate::commands) fn string_literal(value: &str) -> String {
    format!(
        "'{}'",
        value
            .replace('\\', "\\\\")
            .replace('\'', "\\'")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
            .replace('\t', "\\t")
            .replace('\0', "\\0")
    )
}

pub(in crate::commands::db_extra) fn migration_insert_value(
    value: Option<&str>,
    numeric: bool,
) -> String {
    match value {
        None => "NULL".to_string(),
        Some(value) if numeric => value.to_string(),
        Some(value) => string_literal(value),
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

pub(in crate::commands::db_extra) async fn run_query(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
) -> Result<crate::models::QueryResult, String> {
    crate::commands::query::dispatch_query(config, password, sql, None).await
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
    let columns = crate::commands::clickhouse::columns(config, password, schema, table).await?;
    let names = columns.iter().map(|column| column.name.clone()).collect();
    let types = columns
        .iter()
        .map(|column| column.data_type.clone())
        .collect();
    let sql = buffered_select_sql(schema, table, selected_columns, where_sql, row_limit);
    let _ = (id, ss_pool, registry);
    let result = run_query(config, password, &sql)
        .await
        .map_err(|error| format!("读取源数据失败: {error}"))?;
    Ok((result.columns, result.rows, names, types))
}

pub(in crate::commands::db_extra) fn quote_identifier(value: &str) -> String {
    format!("`{}`", value.replace('`', "``"))
}

pub(in crate::commands::db_extra) fn table_ref(schema: &str, table: &str) -> String {
    if schema.is_empty() {
        quote_identifier(table)
    } else {
        format!("{}.{}", quote_identifier(schema), quote_identifier(table))
    }
}

pub(in crate::commands::db_extra) fn table_exists_sql(schema: &str, table: &str) -> String {
    let database = if schema.is_empty() {
        "currentDatabase()".to_string()
    } else {
        format!("'{}'", schema.replace('\'', "''"))
    };
    format!(
        "SELECT 1 FROM system.tables WHERE database={database} AND name='{}'",
        table.replace('\'', "''")
    )
}

pub(in crate::commands::db_extra) async fn target_table_exists(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<bool, String> {
    let result = run_query(config, password, &table_exists_sql(schema, table)).await?;
    Ok(!result.rows.is_empty())
}

pub(in crate::commands::db_extra) fn select_parts(row_limit: u64) -> (String, String) {
    if row_limit == 0 {
        (String::new(), String::new())
    } else {
        (String::new(), format!(" LIMIT {row_limit}"))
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
    backup_ref: &str,
    _backup_table: &str,
) -> String {
    format!("RENAME TABLE {target_ref} TO {backup_ref}")
}

pub(in crate::commands::db_extra) fn restore_backup_sql(
    backup_ref: &str,
    target_ref: &str,
    _target_table: &str,
) -> String {
    format!("RENAME TABLE {backup_ref} TO {target_ref}")
}

pub(in crate::commands::db_extra) async fn cleanup_migration_target(
    config: &ConnConfig,
    password: Option<&str>,
    target_ref: &str,
    _registry: &DriverRegistry,
) -> Result<(), String> {
    run_query(
        config,
        password,
        &format!("DROP TABLE IF EXISTS {target_ref}"),
    )
    .await
    .map(|_| ())
    .map_err(|e| {
        format!(
            "ClickHouse 清理迁移目标 {target_ref} 失败，目标状态未确认，请手工核对，禁止盲目重试: {e}"
        )
    })
}

pub(in crate::commands::db_extra) async fn cleanup_created_target(
    config: &ConnConfig,
    password: Option<&str>,
    id: &str,
    target_ref: &str,
    ss_pool: &SsPool,
    _registry: &DriverRegistry,
) -> Option<String> {
    let _ = (id, ss_pool);
    run_query(config, password, &format!("DROP TABLE {target_ref}"))
        .await
        .err()
}

pub(in crate::commands::db_extra) async fn migration_row_count(
    config: &ConnConfig,
    password: Option<&str>,
    id: &str,
    table_ref: &str,
    ss_pool: &SsPool,
    registry: &DriverRegistry,
) -> Option<u64> {
    let _ = (id, ss_pool, registry);
    run_query(
        config,
        password,
        &format!("SELECT COUNT(*) FROM {table_ref}"),
    )
    .await
    .ok()
    .and_then(|result| {
        result
            .rows
            .first()
            .and_then(|row| row.first())
            .and_then(|value| value.as_deref())
            .and_then(|value| value.parse::<u64>().ok())
    })
}

pub(in crate::commands::db_extra) fn retained_backup_cleanup_error(
    backup_ref: &str,
    error: &str,
) -> String {
    format!(
        "迁移数据已写入目标表，但清理旧表备份失败，备份仍保留 {backup_ref}，请手工核对后再处理: {error}"
    )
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
        return Err("ClickHouse 跨连接迁移必须明确源数据库和目标数据库".into());
    }
    let raw = crate::commands::clickhouse::table_ddl(
        src_config,
        src_password,
        source_schema,
        source_table,
    )
    .await?;
    let ddl = rewrite_table_ddl(
        &raw,
        source_schema,
        source_table,
        target_schema,
        target_table,
    )?;
    let _ = (ss_pool, registry);
    run_query(dst_config, dst_password, &ddl)
        .await
        .map_err(|e| format!("按源表定义创建 ClickHouse 目标表失败: {e}"))?;
    Ok(())
}

pub fn rewrite_table_ddl(
    raw: &str,
    src_schema: &str,
    src_table: &str,
    dst_schema: &str,
    dst_table: &str,
) -> Result<String, String> {
    let src_ref = table_ref(src_schema, src_table);
    let dst_ref = table_ref(dst_schema, dst_table);
    let leading = raw.len() - raw.trim_start().len();
    let lower = raw.to_ascii_lowercase();
    let keyword = "create table";
    if !lower[leading..].starts_with(keyword) {
        return Err("ClickHouse 源表 DDL 格式或表名与元数据不一致，已拒绝改写".into());
    }
    let mut start = leading + keyword.len();
    while raw[start..]
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_whitespace())
    {
        start += 1;
    }
    if lower[start..].starts_with("if") {
        let after_if = start + 2;
        if !raw[after_if..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace())
        {
            return Err("ClickHouse 源表 DDL 格式或表名与元数据不一致，已拒绝改写".into());
        }
        start = after_if;
        while raw[start..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace())
        {
            start += 1;
        }
        for token in ["not", "exists"] {
            if !lower[start..].starts_with(token) {
                return Err("ClickHouse 源表 DDL 格式或表名与元数据不一致，已拒绝改写".into());
            }
            start += token.len();
            if token != "exists" {
                while raw[start..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_whitespace())
                {
                    start += 1;
                }
            }
        }
        while raw[start..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace())
        {
            start += 1;
        }
    }
    if !raw[start..].starts_with(&src_ref) {
        return Err("ClickHouse 源表 DDL 格式或表名与元数据不一致，已拒绝改写".into());
    }
    let mut out = raw.to_string();
    out.replace_range(start..start + src_ref.len(), &dst_ref);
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

    fn rename_backup_sql(&self, target_ref: &str, backup_ref: &str, backup_table: &str) -> String {
        rename_backup_sql(target_ref, backup_ref, backup_table)
    }

    fn restore_backup_sql(&self, backup_ref: &str, target_ref: &str, target_table: &str) -> String {
        restore_backup_sql(backup_ref, target_ref, target_table)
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
        _registry: &DriverRegistry,
    ) -> Result<Vec<ColumnInfo>, String> {
        crate::commands::clickhouse::columns(config, password, schema, table).await
    }

    async fn run_query(
        &self,
        _id: &str,
        config: &ConnConfig,
        password: Option<&str>,
        sql: &str,
        _ss_pool: &SsPool,
        _registry: &DriverRegistry,
    ) -> Result<crate::models::QueryResult, String> {
        run_query(config, password, sql).await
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
        _id: &str,
        config: &ConnConfig,
        password: Option<&str>,
        target_ref: &str,
        _ss_pool: &SsPool,
        registry: &DriverRegistry,
    ) -> Option<String> {
        cleanup_migration_target(config, password, target_ref, registry)
            .await
            .err()
    }

    async fn cleanup_partial_create(
        &self,
        id: &str,
        config: &ConnConfig,
        password: Option<&str>,
        target_ref: &str,
        ss_pool: &SsPool,
        registry: &DriverRegistry,
    ) -> Option<String> {
        let _ = (id, ss_pool);
        cleanup_migration_target(config, password, target_ref, registry)
            .await
            .err()
    }

    async fn count_rows(
        &self,
        id: &str,
        config: &ConnConfig,
        password: Option<&str>,
        target_ref: &str,
        ss_pool: &SsPool,
        registry: &DriverRegistry,
    ) -> Option<u64> {
        migration_row_count(config, password, id, target_ref, ss_pool, registry).await
    }

    fn backup_cleanup_error(&self, backup_ref: &str, error: &str) -> Option<String> {
        Some(retained_backup_cleanup_error(backup_ref, error))
    }
}

pub(in crate::commands::db_extra) async fn migrate_same_engine(
    request: super::super::same_engine::SameEngineRequest<'_>,
) -> Result<MigrateResult, String> {
    super::super::same_engine::migrate(&SameEngine, request).await
}

#[cfg(test)]
mod tests {
    use super::{
        buffered_select_sql, is_numeric_type, migration_insert_value, quote_identifier,
        rename_backup_sql, restore_backup_sql, retained_backup_cleanup_error, select_parts,
        string_literal, table_exists_sql, table_ref,
    };

    #[test]
    fn clickhouse_migration_sql_helpers_are_byte_exact() {
        assert_eq!(quote_identifier("a`b"), "`a``b`");
        assert_eq!(table_ref("", "orders"), "`orders`");
        assert_eq!(table_ref("sales", "orders"), "`sales`.`orders`");
        assert_eq!(
            table_exists_sql("", "o'rders"),
            "SELECT 1 FROM system.tables WHERE database=currentDatabase() AND name='o''rders'"
        );
        assert_eq!(
            table_exists_sql("sales", "orders"),
            "SELECT 1 FROM system.tables WHERE database='sales' AND name='orders'"
        );
        assert_eq!(select_parts(0), (String::new(), String::new()));
        assert_eq!(select_parts(5), (String::new(), " LIMIT 5".into()));
        assert_eq!(
            buffered_select_sql(
                "sales",
                "orders",
                Some(&["id".into(), "display name".into()]),
                " WHERE id > 2",
                5,
            ),
            "SELECT `id`, `display name` FROM `sales`.`orders` WHERE id > 2 LIMIT 5"
        );
        assert_eq!(
            rename_backup_sql("`sales`.`orders`", "`sales`.`backup`", "backup"),
            "RENAME TABLE `sales`.`orders` TO `sales`.`backup`"
        );
        assert_eq!(
            restore_backup_sql("`sales`.`backup`", "`sales`.`orders`", "orders"),
            "RENAME TABLE `sales`.`backup` TO `sales`.`orders`"
        );
        assert_eq!(string_literal("a'b\\c\n"), "'a\\'b\\\\c\\n'");
        assert_eq!(migration_insert_value(None, false), "NULL");
        assert_eq!(migration_insert_value(Some("001"), true), "001");
        assert_eq!(
            migration_insert_value(Some("O'Reilly\\path"), false),
            "'O\\'Reilly\\\\path'"
        );
        assert!(is_numeric_type("UInt64"));
        assert!(is_numeric_type("Decimal(10, 2)"));
        assert!(!is_numeric_type("String"));
        assert_eq!(
            retained_backup_cleanup_error("sales.backup", "connection lost"),
            "迁移数据已写入目标表，但清理旧表备份失败，备份仍保留 sales.backup，请手工核对后再处理: connection lost"
        );
    }
}
