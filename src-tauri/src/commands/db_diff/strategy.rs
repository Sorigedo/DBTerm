use crate::models::ConnType;
use std::future::Future;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StrategyKind {
    Mysql,
    Mariadb,
    Tidb,
    OceanBase,
    Postgres,
    KingBase,
    OpenGauss,
    Sqlite,
}

pub(super) fn strategy_kind_for(conn_type: &ConnType) -> Option<StrategyKind> {
    match conn_type {
        ConnType::Mysql => Some(StrategyKind::Mysql),
        ConnType::Mariadb => Some(StrategyKind::Mariadb),
        ConnType::Tidb => Some(StrategyKind::Tidb),
        ConnType::OceanBase => Some(StrategyKind::OceanBase),
        ConnType::Postgres => Some(StrategyKind::Postgres),
        ConnType::KingBase => Some(StrategyKind::KingBase),
        ConnType::OpenGauss => Some(StrategyKind::OpenGauss),
        ConnType::Sqlite => Some(StrategyKind::Sqlite),
        ConnType::Oracle
        | ConnType::SqlServer
        | ConnType::ClickHouse
        | ConnType::Duckdb
        | ConnType::Redis
        | ConnType::Mongodb
        | ConnType::Local
        | ConnType::Ssh => None,
    }
}

pub(super) fn unsupported_error(conn_type: &ConnType) -> &'static str {
    match conn_type {
        ConnType::Oracle | ConnType::SqlServer | ConnType::ClickHouse | ConnType::Duckdb => {
            "当前引擎尚未提供无损类型解码与一致性快照，已拒绝生成可靠性不足的数据对比结果"
        }
        _ => "暂不支持此连接类型的数据对比",
    }
}

#[cfg(test)]
pub(super) fn strategy_pair_for(
    source: &ConnType,
    destination: &ConnType,
) -> Option<(StrategyKind, StrategyKind)> {
    Some((strategy_kind_for(source)?, strategy_kind_for(destination)?))
}

pub(super) type ColumnSignature = (String, String, String, String, String);

pub(super) struct TableTarget {
    pub schema: String,
    pub table: String,
    pub primary_keys: Vec<String>,
}

pub(super) struct RowBatch {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
}

#[async_trait::async_trait]
pub(super) trait DataDiffStrategy: Send {
    async fn prepare(&mut self) -> Result<Vec<ColumnSignature>, String>;
    async fn next_chunk(&mut self, cursor: Option<&[Option<String>]>) -> Result<RowBatch, String>;
    async fn finish(&mut self, commit: bool) -> Result<(), String>;
}

pub(super) async fn finish_started_transaction<F, Fut>(
    started: &mut bool,
    finish: F,
) -> Result<(), String>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    if !*started {
        return Ok(());
    }
    finish().await?;
    *started = false;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::models::ConnType;

    #[tokio::test]
    async fn failed_commit_keeps_transaction_started_for_rollback_retry() {
        let calls = std::cell::Cell::new(0);
        let mut started = true;
        let commit = super::finish_started_transaction(&mut started, || {
            calls.set(calls.get() + 1);
            async { Err("commit failed".to_string()) }
        })
        .await;
        assert_eq!(commit.unwrap_err(), "commit failed");
        assert!(started, "failed commit must leave rollback retry enabled");

        let rollback = super::finish_started_transaction(&mut started, || {
            calls.set(calls.get() + 1);
            async { Ok(()) }
        })
        .await;
        assert!(rollback.is_ok());
        assert_eq!(
            calls.get(),
            2,
            "rollback action must run after commit fails"
        );
        assert!(!started, "successful rollback clears transaction state");
    }

    #[test]
    fn pair_routing_preserves_supported_source_and_destination_matrix() {
        use super::{strategy_kind_for, StrategyKind};

        let connections = [
            ConnType::Mysql,
            ConnType::Postgres,
            ConnType::Sqlite,
            ConnType::Redis,
            ConnType::Tidb,
            ConnType::OceanBase,
            ConnType::Mariadb,
            ConnType::KingBase,
            ConnType::OpenGauss,
            ConnType::ClickHouse,
            ConnType::Mongodb,
            ConnType::Duckdb,
            ConnType::SqlServer,
            ConnType::Oracle,
            ConnType::Local,
            ConnType::Ssh,
        ];
        let expected = [
            Some(StrategyKind::Mysql),
            Some(StrategyKind::Postgres),
            Some(StrategyKind::Sqlite),
            None,
            Some(StrategyKind::Tidb),
            Some(StrategyKind::OceanBase),
            Some(StrategyKind::Mariadb),
            Some(StrategyKind::KingBase),
            Some(StrategyKind::OpenGauss),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ];

        for (source_index, source) in connections.iter().enumerate() {
            for (destination_index, destination) in connections.iter().enumerate() {
                let expected_pair = expected[source_index].zip(expected[destination_index]);
                assert_eq!(
                    super::strategy_pair_for(source, destination),
                    expected_pair,
                    "{source:?} -> {destination:?}"
                );
                assert_eq!(
                    strategy_kind_for(source),
                    expected[source_index],
                    "source strategy for {source:?}"
                );
                assert_eq!(
                    strategy_kind_for(destination),
                    expected[destination_index],
                    "destination strategy for {destination:?}"
                );
            }
        }
    }

    #[test]
    fn strategy_kind_is_selected_for_each_supported_database_protocol() {
        use super::{strategy_kind_for, StrategyKind};

        assert_eq!(
            strategy_kind_for(&ConnType::Mysql),
            Some(StrategyKind::Mysql)
        );
        assert_eq!(
            strategy_kind_for(&ConnType::Mariadb),
            Some(StrategyKind::Mariadb)
        );
        assert_eq!(strategy_kind_for(&ConnType::Tidb), Some(StrategyKind::Tidb));
        assert_eq!(
            strategy_kind_for(&ConnType::OceanBase),
            Some(StrategyKind::OceanBase)
        );
        assert_eq!(
            strategy_kind_for(&ConnType::Postgres),
            Some(StrategyKind::Postgres)
        );
        assert_eq!(
            strategy_kind_for(&ConnType::KingBase),
            Some(StrategyKind::KingBase)
        );
        assert_eq!(
            strategy_kind_for(&ConnType::OpenGauss),
            Some(StrategyKind::OpenGauss)
        );
        assert_eq!(
            strategy_kind_for(&ConnType::Sqlite),
            Some(StrategyKind::Sqlite)
        );
        assert_eq!(strategy_kind_for(&ConnType::SqlServer), None);
        assert_eq!(strategy_kind_for(&ConnType::Oracle), None);
        assert_eq!(strategy_kind_for(&ConnType::Duckdb), None);
        assert_eq!(strategy_kind_for(&ConnType::ClickHouse), None);
        assert_eq!(strategy_kind_for(&ConnType::Redis), None);
        assert_eq!(strategy_kind_for(&ConnType::Mongodb), None);
    }

    #[test]
    fn unsupported_error_text_matches_the_baseline_by_connection_type() {
        let reliability_error =
            "当前引擎尚未提供无损类型解码与一致性快照，已拒绝生成可靠性不足的数据对比结果";
        for conn_type in [
            ConnType::Oracle,
            ConnType::SqlServer,
            ConnType::ClickHouse,
            ConnType::Duckdb,
        ] {
            assert_eq!(super::unsupported_error(&conn_type), reliability_error);
        }

        let generic_error = "暂不支持此连接类型的数据对比";
        for conn_type in [ConnType::Redis, ConnType::Mongodb, ConnType::Local, ConnType::Ssh] {
            assert_eq!(super::unsupported_error(&conn_type), generic_error);
        }
    }
}
