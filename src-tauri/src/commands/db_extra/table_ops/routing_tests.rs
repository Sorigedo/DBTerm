use super::{engine_for, supports, TableEngine, TableOperation};
use crate::models::ConnType;

#[test]
fn table_operation_routes_preserve_database_engine_groups() {
    let cases = [
        (ConnType::Mysql, TableEngine::Mysql),
        (ConnType::Mariadb, TableEngine::Mysql),
        (ConnType::Tidb, TableEngine::Mysql),
        (ConnType::OceanBase, TableEngine::Mysql),
        (ConnType::Postgres, TableEngine::Postgres),
        (ConnType::KingBase, TableEngine::Postgres),
        (ConnType::OpenGauss, TableEngine::Postgres),
        (ConnType::Sqlite, TableEngine::Sqlite),
        (ConnType::Oracle, TableEngine::Oracle),
        (ConnType::Duckdb, TableEngine::Duckdb),
        (ConnType::SqlServer, TableEngine::SqlServer),
        (ConnType::ClickHouse, TableEngine::ClickHouse),
        (ConnType::Redis, TableEngine::Other),
        (ConnType::Mongodb, TableEngine::Other),
        (ConnType::Ssh, TableEngine::Other),
        (ConnType::Local, TableEngine::Other),
    ];

    for (conn_type, expected) in cases {
        assert_eq!(engine_for(&conn_type), expected, "{conn_type:?}");
    }
}

#[test]
fn table_operation_support_matrix_matches_existing_dispatchers() {
    use TableEngine::*;
    use TableOperation::*;

    let cases = [
        (Mysql, [true, true, true, true, true, true, true]),
        (Postgres, [true, true, true, true, true, true, false]),
        (Sqlite, [true, true, true, true, true, true, false]),
        (Oracle, [true, true, true, true, true, true, false]),
        (Duckdb, [true, true, true, true, true, true, false]),
        (SqlServer, [true, true, true, true, true, true, false]),
        (ClickHouse, [false, false, false, true, true, true, false]),
        (Other, [false, false, false, false, false, false, false]),
    ];

    for (engine, expected) in cases {
        let actual = [
            supports(engine, Insert),
            supports(engine, DraftInsert),
            supports(engine, Delete),
            supports(engine, Truncate),
            supports(engine, Drop),
            supports(engine, Rename),
            supports(engine, Copy),
        ];
        assert_eq!(actual, expected, "{engine:?}");
    }
}
