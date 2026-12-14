use crate::models::ConnType;
use super::strategy::{routine_list_route, supports, QueryCapability, RoutineListRoute};

#[test]
fn routine_list_route_preserves_conn_type_support_matrix() {
    use ConnType::*;

    for (kind, expected) in [
        (Mysql, RoutineListRoute::Mysql),
        (Mariadb, RoutineListRoute::Mysql),
        (Tidb, RoutineListRoute::Mysql),
        (OceanBase, RoutineListRoute::Mysql),
        (Postgres, RoutineListRoute::Postgres),
        (KingBase, RoutineListRoute::Postgres),
        (OpenGauss, RoutineListRoute::Postgres),
        (SqlServer, RoutineListRoute::SqlServer),
        (Oracle, RoutineListRoute::Oracle),
        (Sqlite, RoutineListRoute::Unsupported),
        (ClickHouse, RoutineListRoute::Unsupported),
        (Duckdb, RoutineListRoute::Unsupported),
        (Redis, RoutineListRoute::Unsupported),
        (Mongodb, RoutineListRoute::Unsupported),
        (Ssh, RoutineListRoute::Unsupported),
        (Local, RoutineListRoute::Unsupported),
    ] {
        assert_eq!(routine_list_route(&kind), expected, "{kind:?}");
        assert_eq!(
            supports(&kind, QueryCapability::ListRoutines),
            expected != RoutineListRoute::Unsupported,
            "capability matrix differs for {kind:?}"
        );
    }
}

#[test]
fn query_strategy_preserves_engine_capability_matrix() {
    use ConnType::*;
    use QueryCapability::*;

    let cases = [
        (Mysql, true, true, true, true, true, true, true, true, true),
        (Mariadb, true, true, true, true, true, true, true, true, true),
        (Tidb, true, true, true, true, true, true, true, true, true),
        (OceanBase, true, true, true, true, true, true, true, true, true),
        (Postgres, true, true, true, true, true, true, true, true, true),
        (KingBase, true, true, true, true, true, true, true, true, true),
        (OpenGauss, true, true, true, true, true, true, true, true, true),
        (Sqlite, true, true, true, true, true, true, true, false, true),
        (Duckdb, true, true, true, true, false, true, true, false, false),
        (SqlServer, true, true, true, true, true, true, true, true, true),
        (Oracle, true, true, true, true, true, true, true, true, true),
        (ClickHouse, true, true, true, true, false, true, true, false, false),
        (Redis, false, true, false, false, false, false, false, false, false),
        (Mongodb, false, true, false, false, false, false, false, false, false),
        (Ssh, false, false, false, false, false, false, false, false, false),
        (Local, false, false, false, false, false, false, false, false, false),
    ];

    for (kind, query, schemas, tables, columns, batch_columns, table_meta, table_ddl, routines, inline_edit) in cases {
        let expected = [query, schemas, tables, columns, batch_columns, table_meta, table_ddl, routines, inline_edit];
        let actual = [
            supports(&kind, Execute),
            supports(&kind, ListSchemas),
            supports(&kind, ListTables),
            supports(&kind, TableColumns),
            supports(&kind, SchemaColumns),
            supports(&kind, TableMetadata),
            supports(&kind, TableDdl),
            supports(&kind, ListRoutines),
            supports(&kind, InlineEdit),
        ];
        assert_eq!(actual, expected, "{kind:?}");
    }
}

#[test]
fn query_strategy_keeps_bulk_edit_and_routine_definition_boundaries() {
    use ConnType::*;
    use QueryCapability::*;

    for kind in [Mysql, Mariadb, Tidb, OceanBase, Postgres, KingBase, OpenGauss, Sqlite] {
        assert!(supports(&kind, BulkEdit), "{kind:?}");
    }
    for kind in [Duckdb, SqlServer, Oracle, ClickHouse, Redis, Mongodb, Ssh, Local] {
        assert!(!supports(&kind, BulkEdit), "{kind:?}");
    }
    for kind in [Mysql, Mariadb, Tidb, OceanBase, Postgres, KingBase, OpenGauss, SqlServer, Oracle] {
        assert!(supports(&kind, RoutineDdl), "{kind:?}");
    }
    for kind in [Sqlite, Duckdb, ClickHouse, Redis, Mongodb, Ssh, Local] {
        assert!(!supports(&kind, RoutineDdl), "{kind:?}");
    }
}

#[test]
fn query_strategy_preserves_explicit_non_sql_route_errors() {
    use ConnType::*;

    for (kind, expected) in [
        (Redis, "Redis 不支持 SQL 查询"),
        (Mongodb, "MongoDB 请使用专属 mongo_* 命令"),
        (Duckdb, "DuckDB 请通过 execute_query（含 duck_pool/registry）调用"),
        (SqlServer, "SQL Server 请通过顶层 execute_query 命令调用（需要 SsPool）"),
        (Oracle, "Oracle 请通过顶层 execute_query 命令调用（需要 registry）"),
        (Ssh, "此连接类型不是数据库连接"),
        (Local, "此连接类型不是数据库连接"),
    ] {
        assert_eq!(super::strategy::query_route_error(&kind), expected, "{kind:?}");
    }
}

#[test]
fn mysql_protocol_helpers_match_the_query_facade() {
    let scripts = [
        "SET @value = 'a;b'; SELECT @value;",
        "PREPARE stmt FROM 'SELECT 1'; EXECUTE stmt; DEALLOCATE PREPARE stmt",
        "CREATE TRIGGER t BEFORE INSERT ON x FOR EACH ROW SET @x = 1",
        "SELECT 'literal @x; still literal' /* @ignored */",
    ];
    for sql in scripts {
        assert_eq!(
            super::mysql::needs_text_protocol(sql),
            super::needs_text_protocol(sql),
            "protocol route differs for {sql}"
        );
        assert_eq!(
            super::mysql::admin_statements(sql, false),
            super::mysql_admin_statements(sql, false),
            "session splitting differs for {sql}"
        );
    }
    let trigger = "CREATE TRIGGER t BEFORE INSERT ON x FOR EACH ROW SET @x = 1;";
    assert_eq!(
        super::mysql::admin_statements(trigger, true),
        vec![trigger.to_string()]
    );
}

#[test]
fn mysql_context_validate_only_preserves_empty_result_and_missing_context_error() {
    let context: super::MysqlStatementContext = serde_json::from_value(serde_json::json!({
        "sqlMode": "",
        "characterSetClient": "utf8mb4",
        "collationConnection": "utf8mb4_unicode_ci"
    })).unwrap();
    let result = super::mysql::context_validate_only(Some(&context)).unwrap();
    assert!(result.columns.is_empty());
    assert!(result.rows.is_empty());
    assert_eq!(result.rows_affected, 0);
    assert_eq!(result.execution_time_ms, 0);
    assert!(!result.truncated);
    assert!(!result.is_select);
    assert_eq!(
        super::mysql::context_validate_only(None).unwrap_err(),
        "触发器编码预检必须提供完整会话上下文"
    );
}

#[tokio::test]
async fn sqlite_attached_schema_tables_keep_main_unknown_and_attached_behavior() {
    use sqlx::ConnectOptions;

    let path = std::env::temp_dir().join(format!("dbterm-query-{}.sqlite", uuid::Uuid::new_v4()));
    let attached_path = std::env::temp_dir().join(format!("dbterm-attached-{}.sqlite", uuid::Uuid::new_v4()));
    let config: crate::models::ConnConfig = serde_json::from_value(serde_json::json!({
        "id": "sqlite-query-parity",
        "name": "sqlite-query-parity",
        "type": "sqlite",
        "host": null,
        "port": null,
        "username": null,
        "database": null,
        "filePath": path.to_string_lossy().into_owned(),
        "sshKeyPath": null,
        "useSsl": false,
        "createdAt": 0,
        "updatedAt": 0
    })).unwrap();
    let main_options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true);
    let main = main_options.connect().await.unwrap();
    sqlx::Connection::close(main).await.unwrap();
    let attached_options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&attached_path)
        .create_if_missing(true);
    let mut attached = attached_options.connect().await.unwrap();
    sqlx::query("CREATE TABLE attached_table(id INTEGER)").execute(&mut attached).await.unwrap();
    sqlx::query("CREATE VIEW attached_view AS SELECT id FROM attached_table").execute(&mut attached).await.unwrap();
    sqlx::Connection::close(attached).await.unwrap();

    assert!(super::sqlite::tables_for_schema(&config, "main", &[]).await.unwrap().is_none());
    assert_eq!(
        super::sqlite::tables_for_schema(&config, "missing", &[]).await.unwrap_err(),
        "找不到附加库 'missing'"
    );
    let tables = super::sqlite::tables_for_schema(
        &config,
        "attached",
        &[("attached".into(), attached_path.to_string_lossy().into_owned())],
    ).await.unwrap().unwrap();
    assert_eq!(tables.iter().find(|table| table.name == "attached_table").map(|table| table.is_view), Some(false));
    assert_eq!(tables.iter().find(|table| table.name == "attached_view").map(|table| table.is_view), Some(true));

    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(attached_path);
}

#[test]
fn update_sql_builders_match_the_compatibility_facade_per_engine() {
    let change = super::CellRowUpdate {
        columns: vec!["value".into()],
        values: vec![Some("next".into())],
        pk_columns: vec!["id".into()],
        pk_values: vec![Some("7".into())],
        expected_values: Some(vec![Some("old".into())]),
    };
    let mysql = super::mysql::cell_update_sql("`db`.`items`", &change);
    assert_eq!(mysql, super::updates::cell_update_sql("`db`.`items`", &change, true, None));
    let postgres = super::postgres::cell_update_sql("\"db\".\"items\"", &change, &["text".into()]);
    assert_eq!(postgres, super::updates::cell_update_sql("\"db\".\"items\"", &change, false, Some(&["text".into()])));
    let sqlite = super::sqlite::cell_update_sql("\"items\"", &change);
    assert_eq!(sqlite, super::updates::cell_update_sql("\"items\"", &change, false, None));
}
