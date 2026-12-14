use super::{mysql as mysql_strategy, postgres as postgres_strategy};
use super::{strategy_for_conn_type, UserStrategy};
use crate::models::ConnType;

#[test]
fn production_selector_routes_every_connection_type_explicitly() {
    let cases = [
        (ConnType::Mysql, UserStrategy::Mysql),
        (ConnType::Mariadb, UserStrategy::Mariadb),
        (ConnType::Tidb, UserStrategy::Tidb),
        (ConnType::OceanBase, UserStrategy::OceanBase),
        (ConnType::Postgres, UserStrategy::Postgres),
        (ConnType::KingBase, UserStrategy::KingBase),
        (ConnType::OpenGauss, UserStrategy::OpenGauss),
        (ConnType::Sqlite, UserStrategy::Unsupported),
        (ConnType::Duckdb, UserStrategy::Unsupported),
        (ConnType::Oracle, UserStrategy::Unsupported),
        (ConnType::SqlServer, UserStrategy::Unsupported),
        (ConnType::ClickHouse, UserStrategy::Unsupported),
        (ConnType::Redis, UserStrategy::Unsupported),
        (ConnType::Mongodb, UserStrategy::Unsupported),
        (ConnType::Ssh, UserStrategy::Unsupported),
        (ConnType::Local, UserStrategy::Unsupported),
    ];

    for (conn_type, expected) in cases {
        assert_eq!(
            strategy_for_conn_type(&conn_type),
            expected,
            "unexpected user strategy for {conn_type:?}"
        );
    }
}

#[test]
fn mysql_family_lock_sql_preserves_account_syntax_and_literal_escaping() {
    assert_eq!(
        mysql_strategy::set_user_lock_sql("o'neil", "10.0.0.1", true),
        "ALTER USER 'o\\'neil'@'10.0.0.1' ACCOUNT LOCK"
    );
    assert_eq!(
        mysql_strategy::set_user_lock_sql("alice", "%", false),
        "ALTER USER 'alice'@'%' ACCOUNT UNLOCK"
    );
}

#[test]
fn postgres_family_lock_sql_preserves_role_syntax_and_identifier_quoting() {
    assert_eq!(
        postgres_strategy::set_user_lock_sql("odd\"role", true),
        "ALTER ROLE \"odd\"\"role\" NOLOGIN"
    );
    assert_eq!(
        postgres_strategy::set_user_lock_sql("reader", false),
        "ALTER ROLE \"reader\" LOGIN"
    );
}
