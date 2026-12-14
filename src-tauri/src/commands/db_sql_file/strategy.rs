use crate::models::ConnType;
use async_trait::async_trait;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StrategyKind {
    Mysql,
    Postgres,
    Sqlite,
    Duckdb,
}

pub(super) fn strategy_kind_for(conn_type: &ConnType) -> Option<StrategyKind> {
    match conn_type {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            Some(StrategyKind::Mysql)
        }
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => {
            Some(StrategyKind::Postgres)
        }
        ConnType::Sqlite => Some(StrategyKind::Sqlite),
        ConnType::Duckdb => Some(StrategyKind::Duckdb),
        ConnType::Redis
        | ConnType::Mongodb
        | ConnType::SqlServer
        | ConnType::ClickHouse
        | ConnType::Oracle
        | ConnType::Local
        | ConnType::Ssh => None,
    }
}

#[async_trait]
pub(super) trait SqlFileStrategy: Send {
    async fn before_parse(
        &mut self,
        statements: &mut super::Reader,
        executed: u64,
    ) -> Result<(), String>;

    async fn execute(
        &mut self,
        id: &str,
        config: &crate::models::ConnConfig,
        registry: &crate::commands::driver::DriverRegistry,
        sql: &str,
    ) -> Result<(), String>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ConnType;

    #[test]
    fn production_selector_routes_all_connection_types_explicitly() {
        use ConnType::*;
        let cases = [
            (Mysql, Some(StrategyKind::Mysql)),
            (Mariadb, Some(StrategyKind::Mysql)),
            (Tidb, Some(StrategyKind::Mysql)),
            (OceanBase, Some(StrategyKind::Mysql)),
            (Postgres, Some(StrategyKind::Postgres)),
            (KingBase, Some(StrategyKind::Postgres)),
            (OpenGauss, Some(StrategyKind::Postgres)),
            (Sqlite, Some(StrategyKind::Sqlite)),
            (Duckdb, Some(StrategyKind::Duckdb)),
            (Redis, None),
            (Mongodb, None),
            (SqlServer, None),
            (ClickHouse, None),
            (Oracle, None),
            (Local, None),
            (Ssh, None),
        ];

        for (conn_type, expected) in cases {
            assert_eq!(strategy_kind_for(&conn_type), expected, "{conn_type:?}");
        }
    }
}
