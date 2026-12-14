use super::strategy_for_pair;
use super::strategy::MysqlProtocolProduct as Product;
use super::VerificationStrategy::{CountOnly, MysqlSnapshot};
use crate::models::ConnType;

#[test]
fn verification_strategy_preserves_the_mysql_pair_capability_matrix() {
    let products = [
        (ConnType::Mysql, Product::Mysql),
        (ConnType::Mariadb, Product::MariaDb),
        (ConnType::Tidb, Product::TiDb),
        (ConnType::OceanBase, Product::OceanBase),
    ];
    for (source, source_product) in &products {
        for (target, target_product) in &products {
            assert_eq!(
                strategy_for_pair(source, target),
                MysqlSnapshot {
                    source: *source_product,
                    target: *target_product
                },
                "{source:?} -> {target:?}"
            );
        }
    }

    let count_only = [
        ConnType::Postgres,
        ConnType::KingBase,
        ConnType::OpenGauss,
        ConnType::Sqlite,
        ConnType::Duckdb,
        ConnType::Oracle,
        ConnType::SqlServer,
        ConnType::ClickHouse,
        ConnType::Redis,
        ConnType::Mongodb,
        ConnType::Local,
        ConnType::Ssh,
    ];
    for source in &count_only {
        for target in &count_only {
            assert_eq!(strategy_for_pair(source, target), CountOnly);
        }
        assert_eq!(strategy_for_pair(source, &ConnType::Mysql), CountOnly);
        assert_eq!(strategy_for_pair(&ConnType::Mysql, source), CountOnly);
    }
}
