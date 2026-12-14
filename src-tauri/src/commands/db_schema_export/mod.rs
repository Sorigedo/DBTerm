pub(super) mod mysql;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Strategy {
    Mysql,
}

pub(super) fn select_strategy(conn_type: &crate::models::ConnType) -> Option<Strategy> {
    use crate::models::ConnType;
    match conn_type {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            Some(Strategy::Mysql)
        }
        ConnType::Postgres
        | ConnType::KingBase
        | ConnType::OpenGauss
        | ConnType::Sqlite
        | ConnType::Duckdb
        | ConnType::Redis
        | ConnType::Mongodb
        | ConnType::SqlServer
        | ConnType::ClickHouse
        | ConnType::Oracle
        | ConnType::Local
        | ConnType::Ssh => None,
    }
}

#[cfg(test)]
mod selector_tests {
    use crate::models::ConnType;

    #[test]
    fn production_selector_covers_every_connection_type() {
        use super::select_strategy;
        use super::Strategy;

        let cases = [
            (ConnType::Local, None),
            (ConnType::Ssh, None),
            (ConnType::Mysql, Some(Strategy::Mysql)),
            (ConnType::Postgres, None),
            (ConnType::Sqlite, None),
            (ConnType::Redis, None),
            (ConnType::Tidb, Some(Strategy::Mysql)),
            (ConnType::OceanBase, Some(Strategy::Mysql)),
            (ConnType::Mariadb, Some(Strategy::Mysql)),
            (ConnType::KingBase, None),
            (ConnType::OpenGauss, None),
            (ConnType::ClickHouse, None),
            (ConnType::Mongodb, None),
            (ConnType::Duckdb, None),
            (ConnType::SqlServer, None),
            (ConnType::Oracle, None),
        ];

        for (conn_type, expected) in cases {
            assert_eq!(select_strategy(&conn_type), expected, "{conn_type:?}");
        }
    }
}
