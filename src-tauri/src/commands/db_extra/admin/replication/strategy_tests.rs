use super::{mysql, postgres};
use super::{
    route_backup_integrity, route_drop_partition, route_list_partitions, route_list_sequences,
    route_replication_status, route_set_auto_increment, route_truncate_partition, Engine,
};
use crate::models::ConnType;

#[test]
fn each_replication_command_selector_covers_every_connection_type() {
    let cases = [
        (ConnType::Local, [None; 7]),
        (ConnType::Ssh, [None; 7]),
        (
            ConnType::Mysql,
            [
                Some(Engine::Mysql),
                Some(Engine::Mysql),
                Some(Engine::Mysql),
                Some(Engine::Mysql),
                Some(Engine::Mysql),
                Some(Engine::Mysql),
                Some(Engine::Mysql),
            ],
        ),
        (
            ConnType::Postgres,
            [
                Some(Engine::Postgres),
                Some(Engine::Postgres),
                Some(Engine::Postgres),
                Some(Engine::Postgres),
                Some(Engine::Postgres),
                Some(Engine::Postgres),
                Some(Engine::Postgres),
            ],
        ),
        (
            ConnType::Sqlite,
            [None, Some(Engine::Sqlite), None, None, None, None, None],
        ),
        (ConnType::Redis, [None; 7]),
        (
            ConnType::Tidb,
            [
                Some(Engine::Tidb),
                Some(Engine::Tidb),
                Some(Engine::Tidb),
                Some(Engine::Tidb),
                Some(Engine::Tidb),
                Some(Engine::Tidb),
                Some(Engine::Tidb),
            ],
        ),
        (
            ConnType::OceanBase,
            [
                Some(Engine::OceanBase),
                Some(Engine::OceanBase),
                Some(Engine::OceanBase),
                Some(Engine::OceanBase),
                Some(Engine::OceanBase),
                Some(Engine::OceanBase),
                Some(Engine::OceanBase),
            ],
        ),
        (
            ConnType::Mariadb,
            [
                Some(Engine::Mariadb),
                Some(Engine::Mariadb),
                Some(Engine::Mariadb),
                Some(Engine::Mariadb),
                Some(Engine::Mariadb),
                Some(Engine::Mariadb),
                Some(Engine::Mariadb),
            ],
        ),
        (
            ConnType::KingBase,
            [
                Some(Engine::KingBase),
                Some(Engine::KingBase),
                Some(Engine::KingBase),
                Some(Engine::KingBase),
                Some(Engine::KingBase),
                Some(Engine::KingBase),
                Some(Engine::KingBase),
            ],
        ),
        (
            ConnType::OpenGauss,
            [
                Some(Engine::OpenGauss),
                Some(Engine::OpenGauss),
                Some(Engine::OpenGauss),
                Some(Engine::OpenGauss),
                Some(Engine::OpenGauss),
                Some(Engine::OpenGauss),
                Some(Engine::OpenGauss),
            ],
        ),
        (ConnType::ClickHouse, [None; 7]),
        (ConnType::Mongodb, [None; 7]),
        (
            ConnType::Duckdb,
            [None, Some(Engine::Duckdb), None, None, None, None, None],
        ),
        (ConnType::SqlServer, [None; 7]),
        (ConnType::Oracle, [None; 7]),
    ];

    for (conn_type, expected) in cases {
        let actual = [
            route_replication_status(&conn_type),
            route_backup_integrity(&conn_type),
            route_list_sequences(&conn_type),
            route_set_auto_increment(&conn_type),
            route_list_partitions(&conn_type),
            route_drop_partition(&conn_type),
            route_truncate_partition(&conn_type),
        ];
        assert_eq!(actual, expected, "routes for {conn_type:?}");
    }
}

#[test]
fn mysql_partition_strategy_preserves_alter_table_partition_syntax() {
    assert_eq!(
        mysql::set_auto_increment_sql("app", "orders", 17),
        "ALTER TABLE `app`.`orders` AUTO_INCREMENT = 17"
    );
    assert_eq!(
        mysql::drop_partition_sql("app", "orders", "p_old"),
        "ALTER TABLE `app`.`orders` DROP PARTITION `p_old`"
    );
    assert_eq!(
        mysql::truncate_partition_sql("", "orders", "p_current"),
        "ALTER TABLE `orders` TRUNCATE PARTITION `p_current`"
    );
}

#[test]
fn postgres_partition_strategy_preserves_child_table_operations_and_defaults() {
    assert_eq!(
        postgres::set_auto_increment_sql("", "orders", 17),
        "SELECT setval(\"public\".\"orders\", 17)"
    );
    assert_eq!(
        postgres::drop_partition_sql("", "p_old"),
        "DROP TABLE IF EXISTS \"public\".\"p_old\""
    );
    assert_eq!(
        postgres::truncate_partition_sql("app", "p_current"),
        "TRUNCATE \"app\".\"p_current\""
    );
}
