use super::{mysql, postgres, route, Engine};
use crate::models::ConnType;

#[test]
fn routines_route_every_connection_type_through_the_production_selector() {
    let cases = [
        (ConnType::Local, None),
        (ConnType::Ssh, None),
        (ConnType::Mysql, Some(Engine::Mysql)),
        (ConnType::Postgres, Some(Engine::Postgres)),
        (ConnType::Sqlite, None),
        (ConnType::Redis, None),
        (ConnType::Tidb, Some(Engine::Tidb)),
        (ConnType::OceanBase, Some(Engine::OceanBase)),
        (ConnType::Mariadb, Some(Engine::Mariadb)),
        (ConnType::KingBase, Some(Engine::KingBase)),
        (ConnType::OpenGauss, Some(Engine::OpenGauss)),
        (ConnType::ClickHouse, None),
        (ConnType::Mongodb, None),
        (ConnType::Duckdb, None),
        (ConnType::SqlServer, None),
        (ConnType::Oracle, None),
    ];

    for (conn_type, expected) in cases {
        assert_eq!(route(&conn_type), expected, "route for {conn_type:?}");
    }
}

#[test]
fn mysql_routine_strategy_preserves_backtick_names_and_question_placeholders() {
    assert_eq!(
        mysql::drop_routine_sql("sales`archive", "rotate`daily", "PROCEDURE"),
        "DROP PROCEDURE IF EXISTS `sales``archive`.`rotate``daily`"
    );
    assert_eq!(
        mysql::call_procedure_sql("", "refresh_cache", 2),
        "CALL `refresh_cache`(?, ?)"
    );
}

#[test]
fn postgres_routine_strategy_preserves_public_default_and_numbered_placeholders() {
    assert_eq!(
        postgres::drop_routine_sql("", "refresh\"daily", "FUNCTION"),
        "DROP FUNCTION IF EXISTS \"public\".\"refresh\"\"daily\""
    );
    assert_eq!(
        postgres::call_procedure_sql("ops", "rebuild", 2),
        "CALL \"ops\".\"rebuild\"($1, $2)"
    );
}
