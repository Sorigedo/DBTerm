use crate::models::ConnType;

#[path = "clickhouse.rs"]
mod clickhouse;
#[path = "duckdb.rs"]
mod duckdb;
#[path = "mysql.rs"]
mod mysql;
#[path = "postgres.rs"]
mod postgres;
#[path = "sqlite.rs"]
mod sqlite;
#[path = "sqlserver.rs"]
mod sqlserver;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DbaEngine {
    Mysql,
    Postgres,
    ClickHouse,
    SqlServer,
    Sqlite,
    Duckdb,
    Unsupported,
}

pub(super) fn mysql_family(conn_type: &ConnType) -> Option<DbaEngine> {
    matches!(
        conn_type,
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
    )
    .then_some(DbaEngine::Mysql)
}

pub(super) fn postgres_family(conn_type: &ConnType) -> Option<DbaEngine> {
    matches!(
        conn_type,
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss
    )
    .then_some(DbaEngine::Postgres)
}

pub(super) fn engine_for(conn_type: &ConnType) -> DbaEngine {
    mysql_family(conn_type)
        .or_else(|| postgres_family(conn_type))
        .unwrap_or_else(|| match conn_type {
            ConnType::ClickHouse => DbaEngine::ClickHouse,
            ConnType::SqlServer => DbaEngine::SqlServer,
            ConnType::Sqlite => DbaEngine::Sqlite,
            ConnType::Duckdb => DbaEngine::Duckdb,
            _ => DbaEngine::Unsupported,
        })
}

pub(super) fn query_sql(conn_type: &ConnType, kind: &str) -> Option<String> {
    match engine_for(conn_type) {
        DbaEngine::Mysql => mysql::query_sql(conn_type, kind),
        DbaEngine::Postgres => postgres::query_sql(kind),
        DbaEngine::ClickHouse => clickhouse::query_sql(kind),
        DbaEngine::SqlServer => sqlserver::query_sql(kind),
        DbaEngine::Sqlite => sqlite::query_sql(kind),
        DbaEngine::Duckdb => duckdb::query_sql(kind),
        DbaEngine::Unsupported => None,
    }
}

pub(super) fn health_sql(conn_type: &ConnType) -> Option<&'static str> {
    match engine_for(conn_type) {
        DbaEngine::Postgres => postgres::health_sql(),
        DbaEngine::ClickHouse => clickhouse::health_sql(),
        DbaEngine::SqlServer => sqlserver::health_sql(),
        DbaEngine::Sqlite => sqlite::health_sql(),
        DbaEngine::Duckdb => duckdb::health_sql(),
        DbaEngine::Mysql | DbaEngine::Unsupported => None,
    }
}

pub(super) fn health_supported(conn_type: &ConnType) -> bool {
    engine_for(conn_type) != DbaEngine::Unsupported
}

pub(super) fn mysql_health_status_sql(conn_type: &ConnType) -> Option<[&'static str; 2]> {
    (engine_for(conn_type) == DbaEngine::Mysql).then(mysql::health_status_sql)
}

pub(super) fn embedded_query_note(conn_type: &ConnType, kind: &str) -> Option<&'static str> {
    match (engine_for(conn_type), kind) {
        (DbaEngine::Sqlite, "sessions" | "locks") => Some("SQLite 为嵌入式数据库，无会话 / 锁概念"),
        (DbaEngine::Duckdb, "sessions" | "locks") => Some("DuckDB 为嵌入式数据库，无会话 / 锁概念"),
        (DbaEngine::Sqlite, "topsql") => Some("SQLite 不提供查询统计"),
        (DbaEngine::Duckdb, "topsql") => Some("DuckDB 不提供查询统计"),
        _ => None,
    }
}

pub(super) fn clickhouse_kill_sql(session_id: &str) -> String {
    clickhouse::kill_sql(session_id)
}

pub(super) fn kill_sql(conn_type: &ConnType, session_id: &str) -> Option<String> {
    match engine_for(conn_type) {
        DbaEngine::Mysql => Some(mysql::kill_sql(session_id)),
        DbaEngine::Postgres => Some(postgres::kill_sql(session_id)),
        DbaEngine::SqlServer => Some(sqlserver::kill_sql(session_id)),
        _ => None,
    }
}

pub(super) fn kill_supported(conn_type: &ConnType) -> bool {
    matches!(
        engine_for(conn_type),
        DbaEngine::Mysql | DbaEngine::Postgres | DbaEngine::ClickHouse | DbaEngine::SqlServer
    )
}

pub(super) fn numeric_session_id_required(conn_type: &ConnType) -> bool {
    matches!(
        engine_for(conn_type),
        DbaEngine::Mysql | DbaEngine::Postgres | DbaEngine::SqlServer
    )
}

pub(super) const fn unsupported_query_kind_error() -> &'static str {
    "不支持的查询类型"
}

pub(super) const fn unsupported_panel_error() -> &'static str {
    "该数据库类型的 DBA 面板暂未支持"
}

pub(super) const fn unsupported_kill_error() -> &'static str {
    "该数据库类型不支持终止会话"
}

pub(super) const fn invalid_session_id_error() -> &'static str {
    "无效的会话 ID"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_kinds_keep_engine_specific_support_boundaries() {
        assert!(query_sql(&ConnType::Mysql, "locks").is_some());
        assert!(query_sql(&ConnType::Mariadb, "locks").is_some());
        assert_eq!(query_sql(&ConnType::Sqlite, "sessions"), None);
        assert_eq!(query_sql(&ConnType::Duckdb, "topsql"), None);
        assert_eq!(query_sql(&ConnType::Redis, "metrics"), None);
    }

    #[test]
    fn clickhouse_kill_sql_escapes_query_id_quotes() {
        assert_eq!(
            clickhouse_kill_sql("a'b"),
            "KILL QUERY WHERE query_id='a''b'"
        );
    }

    #[test]
    fn health_and_kill_support_matrix_matches_the_existing_commands() {
        for conn_type in [
            ConnType::Mysql,
            ConnType::Mariadb,
            ConnType::Tidb,
            ConnType::OceanBase,
            ConnType::Postgres,
            ConnType::KingBase,
            ConnType::OpenGauss,
            ConnType::ClickHouse,
            ConnType::SqlServer,
            ConnType::Sqlite,
            ConnType::Duckdb,
        ] {
            assert!(health_supported(&conn_type), "{conn_type:?}");
        }
        for conn_type in [
            ConnType::Redis,
            ConnType::Mongodb,
            ConnType::Oracle,
            ConnType::Local,
            ConnType::Ssh,
        ] {
            assert!(!health_supported(&conn_type), "{conn_type:?}");
        }

        for conn_type in [
            ConnType::Mysql,
            ConnType::Mariadb,
            ConnType::Tidb,
            ConnType::OceanBase,
            ConnType::Postgres,
            ConnType::KingBase,
            ConnType::OpenGauss,
            ConnType::ClickHouse,
            ConnType::SqlServer,
        ] {
            assert!(kill_supported(&conn_type), "{conn_type:?}");
        }
        for conn_type in [
            ConnType::Sqlite,
            ConnType::Duckdb,
            ConnType::Redis,
            ConnType::Mongodb,
            ConnType::Oracle,
            ConnType::Local,
            ConnType::Ssh,
        ] {
            assert!(!kill_supported(&conn_type), "{conn_type:?}");
        }
        assert!(numeric_session_id_required(&ConnType::Mysql));
        assert!(numeric_session_id_required(&ConnType::Postgres));
        assert!(numeric_session_id_required(&ConnType::SqlServer));
        assert!(!numeric_session_id_required(&ConnType::ClickHouse));
    }

    #[test]
    fn kill_sql_and_error_texts_match_the_existing_commands() {
        assert_eq!(kill_sql(&ConnType::Mysql, "12").as_deref(), Some("KILL 12"));
        assert_eq!(
            kill_sql(&ConnType::Postgres, "12").as_deref(),
            Some("SELECT pg_terminate_backend(12)")
        );
        assert_eq!(
            kill_sql(&ConnType::SqlServer, "12").as_deref(),
            Some("KILL 12")
        );
        assert_eq!(kill_sql(&ConnType::Sqlite, "12"), None);
        assert_eq!(unsupported_query_kind_error(), "不支持的查询类型");
        assert_eq!(unsupported_panel_error(), "该数据库类型的 DBA 面板暂未支持");
        assert_eq!(unsupported_kill_error(), "该数据库类型不支持终止会话");
        assert_eq!(invalid_session_id_error(), "无效的会话 ID");
    }

    #[test]
    fn embedded_query_notes_preserve_existing_messages() {
        assert_eq!(
            embedded_query_note(&ConnType::Sqlite, "sessions"),
            Some("SQLite 为嵌入式数据库，无会话 / 锁概念")
        );
        assert_eq!(
            embedded_query_note(&ConnType::Duckdb, "locks"),
            Some("DuckDB 为嵌入式数据库，无会话 / 锁概念")
        );
        assert_eq!(
            embedded_query_note(&ConnType::Sqlite, "topsql"),
            Some("SQLite 不提供查询统计")
        );
        assert_eq!(
            embedded_query_note(&ConnType::Duckdb, "topsql"),
            Some("DuckDB 不提供查询统计")
        );
        assert_eq!(embedded_query_note(&ConnType::Mysql, "sessions"), None);
    }
}
