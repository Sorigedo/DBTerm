use super::{duckdb, mysql, postgres, route, sqlite, Engine, UNSUPPORTED_ERROR};
use crate::models::ConnType;
use crate::{commands::duckdb::DuckPool, models::ConnConfig};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::Mutex;

fn config(conn_type: ConnType) -> ConnConfig {
    serde_json::from_value(serde_json::json!({
        "id": "count-test",
        "name": "count-test",
        "type": conn_type,
        "host": "127.0.0.1",
        "port": 1,
        "useSsl": false,
        "createdAt": 0,
        "updatedAt": 0
    }))
    .unwrap()
}

#[test]
fn count_route_preserves_the_existing_conn_type_matrix() {
    let cases = [
        (ConnType::Local, Engine::Unsupported),
        (ConnType::Ssh, Engine::Unsupported),
        (ConnType::Mysql, Engine::Mysql),
        (ConnType::Postgres, Engine::Postgres),
        (ConnType::Sqlite, Engine::Sqlite),
        (ConnType::Redis, Engine::Unsupported),
        (ConnType::Tidb, Engine::Mysql),
        (ConnType::OceanBase, Engine::Mysql),
        (ConnType::Mariadb, Engine::Mysql),
        (ConnType::KingBase, Engine::Postgres),
        (ConnType::OpenGauss, Engine::Postgres),
        (ConnType::ClickHouse, Engine::Unsupported),
        (ConnType::Mongodb, Engine::Unsupported),
        (ConnType::Duckdb, Engine::Duckdb),
        (ConnType::SqlServer, Engine::Unsupported),
        (ConnType::Oracle, Engine::Unsupported),
    ];

    for (conn_type, expected) in cases {
        assert_eq!(route(&conn_type), expected, "route for {conn_type:?}");
    }
    assert_eq!(UNSUPPORTED_ERROR, "不支持的连接类型");
}

#[test]
fn engine_count_sql_matches_the_pre_extraction_queries() {
    assert_eq!(
        mysql::count_sql("sales", "order`items"),
        "SELECT COUNT(*) FROM `sales`.`order``items`"
    );
    assert_eq!(
        mysql::count_sql("", "order`items"),
        "SELECT COUNT(*) FROM `order``items`"
    );

    assert_eq!(
        postgres::count_sql("", "order\"items"),
        "SELECT COUNT(*) FROM \"public\".\"order\"\"items\""
    );
    assert_eq!(
        postgres::count_sql("sales", "orders"),
        "SELECT COUNT(*) FROM \"sales\".\"orders\""
    );

    assert_eq!(
        sqlite::count_sql("ignored", "order\"items"),
        "SELECT COUNT(*) FROM \"order\"\"items\""
    );

    assert_eq!(
        duckdb::count_sql("sales", "orders"),
        "SELECT COUNT(*) FROM \"sales\".\"orders\""
    );
    assert_eq!(
        duckdb::count_sql("", "orders"),
        "SELECT COUNT(*) FROM \"orders\""
    );
}

#[test]
fn duckdb_count_decoding_keeps_empty_invalid_and_valid_fallbacks() {
    assert_eq!(duckdb::decode_count(None), 0);
    assert_eq!(duckdb::decode_count(Some("not-a-count")), 0);
    assert_eq!(duckdb::decode_count(Some("42")), 42);
}

#[tokio::test]
async fn migration_count_failure_keeps_source_error_aggregation_and_short_circuit() {
    let src = config(ConnType::ClickHouse);
    let dst = config(ConnType::Mysql);
    let duck_pool: DuckPool = Arc::new(Mutex::new(HashMap::new()));
    let registry = Arc::new(Mutex::new(HashMap::new()));

    let result = super::super::verify_one_table(
        &src,
        None,
        "source_schema",
        &dst,
        None,
        "target_schema",
        "items",
        &duck_pool,
        &registry,
    )
    .await;

    assert_eq!(result.src_count, -1);
    assert_eq!(result.dst_count, -1);
    assert_eq!(
        result.error.as_deref(),
        Some("源库计数失败: 不支持的连接类型")
    );
}
