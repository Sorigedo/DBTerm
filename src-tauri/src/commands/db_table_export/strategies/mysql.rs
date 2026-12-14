pub(super) fn quote_identifier(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

pub(super) fn sql_value(_value: &Option<String>) -> Option<String> {
    None
}

pub(super) fn transaction_begin() -> &'static str {
    "BEGIN;\n"
}

pub(super) fn transaction_commit() -> Option<&'static str> {
    Some("COMMIT;\n")
}

pub(super) fn build_table_reference(schema: &str, table: &str) -> (String, String, String) {
    let reference = if schema.is_empty() {
        quote_identifier(table)
    } else {
        format!("{}.{}", quote_identifier(schema), quote_identifier(table))
    };
    (schema.to_string(), table.to_string(), reference)
}

pub async fn open_export_session(
    config: &crate::models::ConnConfig,
    password: Option<&str>,
) -> Result<
    (
        sqlx::mysql::MySqlConnection,
        Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    ),
    String,
> {
    crate::commands::db_extra::mysql_connect(config, password).await
}

pub async fn prepare_sql_export(
    conn: &mut sqlx::mysql::MySqlConnection,
    schema: &str,
    table: &str,
    table_ref: &str,
    structure_only: bool,
) -> Result<(), String> {
    use sqlx::Executor;

    let (steps, validate_engine) = snapshot_plan(table_ref, structure_only);
    for (error_prefix, sql) in steps {
        conn.execute(sql.as_str())
            .await
            .map_err(|e| format!("{error_prefix}: {e}"))?;
    }

    if validate_engine {
        let engine: Option<String> = sqlx::query_scalar("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=COALESCE(NULLIF(?,''),DATABASE()) AND TABLE_NAME=? AND TABLE_TYPE='BASE TABLE'")
            .bind(schema)
            .bind(table)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| e.to_string())?
            .flatten();
        if engine.as_deref() != Some("InnoDB") {
            return Err("可靠 SQL 数据导出要求 InnoDB 基础表，已停止导出".into());
        }
    }
    Ok(())
}

fn snapshot_plan(table_ref: &str, structure_only: bool) -> (Vec<(&'static str, String)>, bool) {
    (
        vec![
            (
                "设置导出快照失败",
                "SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ".into(),
            ),
            (
                "建立导出快照失败",
                "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY".into(),
            ),
            (
                "锁定导出表定义失败",
                format!("SELECT * FROM {table_ref} LIMIT 0"),
            ),
        ],
        !structure_only,
    )
}

pub async fn read_create_table(
    conn: &mut sqlx::mysql::MySqlConnection,
    table_ref: &str,
) -> Result<String, String> {
    use sqlx::Row;

    let row = sqlx::query(&format!("SHOW CREATE TABLE {table_ref}"))
        .fetch_one(conn)
        .await
        .map_err(|e| format!("读取源表建表语句失败: {e}"))?;
    let ddl = row
        .try_get::<String, _>(1)
        .map_err(|e| format!("读取源表建表语句失败: {e}"))?;
    if ddl.trim().is_empty() {
        return Err("源表建表语句为空，已终止导出".into());
    }
    Ok(ddl)
}

pub async fn session_header(conn: &mut sqlx::mysql::MySqlConnection) -> Result<String, String> {
    crate::commands::db_export::mysql_export_session_header(conn).await
}

pub fn sql_header(session_header: &str) -> String {
    format!("{session_header}SET NAMES utf8mb4;\nSET FOREIGN_KEY_CHECKS = 0;\n\n")
}

pub fn sql_footer() -> String {
    format!(
        "\nSET FOREIGN_KEY_CHECKS = 1;\n{}",
        crate::commands::db_export::MYSQL_EXPORT_SESSION_FOOTER
    )
}

pub fn table_ddl_section(table: &str, ddl: &str) -> String {
    let table_ref = quote_identifier(table);
    let ddl = ddl.trim_end();
    let terminator = if ddl.ends_with(';') { "" } else { ";" };
    format!(
        "-- ----------------------------\n-- Table structure for {table}\n-- ----------------------------\nDROP TABLE IF EXISTS {table_ref};\n{ddl}{terminator}\n\n"
    )
}

#[cfg(test)]
mod tests {
    use super::{snapshot_plan, sql_footer, sql_header, table_ddl_section};

    #[test]
    fn mysql_sql_session_header_and_footer_are_byte_exact() {
        assert_eq!(
            sql_header("SET @mode='old';\n").as_bytes(),
            b"SET @mode='old';\nSET NAMES utf8mb4;\nSET FOREIGN_KEY_CHECKS = 0;\n\n"
        );
        assert_eq!(
            sql_footer().as_bytes(),
            b"\nSET FOREIGN_KEY_CHECKS = 1;\nSET SQL_MODE=@DBTERM_OLD_SQL_MODE;\nSET TIME_ZONE=@DBTERM_OLD_TIME_ZONE;\n"
        );
    }

    #[test]
    fn mysql_table_ddl_section_is_byte_exact() {
        let expected = "-- ----------------------------\n-- Table structure for items\n-- ----------------------------\nDROP TABLE IF EXISTS `items`;\nCREATE TABLE `items` (id INT);\n\n";
        assert_eq!(
            table_ddl_section("items", "CREATE TABLE `items` (id INT)  \n"),
            expected
        );
        assert_eq!(
            table_ddl_section("items", "CREATE TABLE `items` (id INT);"),
            expected
        );
    }

    #[test]
    fn mysql_snapshot_plan_preserves_statement_order_and_structure_only_policy() {
        let expected = vec![
            (
                "设置导出快照失败",
                "SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ".to_string(),
            ),
            (
                "建立导出快照失败",
                "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY".to_string(),
            ),
            (
                "锁定导出表定义失败",
                "SELECT * FROM `sales`.`items` LIMIT 0".to_string(),
            ),
        ];
        let (steps, validate_engine) = snapshot_plan("`sales`.`items`", false);
        assert_eq!(steps, expected);
        assert!(validate_engine);

        let (structure_steps, validate_structure_engine) = snapshot_plan("`sales`.`items`", true);
        assert_eq!(structure_steps, expected);
        assert!(!validate_structure_engine);
    }
}
