use crate::models::ConnType;

pub(super) mod incremental;
pub(super) mod same_engine;
pub(in crate::commands::db_extra) mod strategies;
pub(super) mod verification;
pub(super) mod workflow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MigrationDbStrategy {
    Mysql,
    MariaDb,
    TiDb,
    OceanBase,
    Postgres,
    KingBase,
    OpenGauss,
    Sqlite,
    Duckdb,
    Oracle,
    SqlServer,
    ClickHouse,
    Unsupported,
}

pub(super) fn bounded_migration_row_chunks<'a>(
    rows: &'a [Vec<Option<String>>],
    max_rows: usize,
    max_bytes: usize,
) -> impl Iterator<Item = &'a [Vec<Option<String>>]> + 'a {
    let mut start = 0usize;
    let max_rows = max_rows.max(1);
    let max_bytes = max_bytes.max(1);
    std::iter::from_fn(move || {
        if start >= rows.len() {
            return None;
        }
        let mut end = start;
        let mut bytes = 0usize;
        while end < rows.len() && end - start < max_rows {
            let row_bytes = rows[end]
                .iter()
                .map(|value| {
                    std::mem::size_of::<Option<String>>() + value.as_ref().map_or(0, String::len)
                })
                .sum::<usize>();
            if end > start && bytes.saturating_add(row_bytes) > max_bytes {
                break;
            }
            bytes = bytes.saturating_add(row_bytes);
            end += 1;
            if bytes >= max_bytes {
                break;
            }
        }
        let chunk = &rows[start..end];
        start = end;
        Some(chunk)
    })
}

pub(super) const MAX_MIGRATION_SQL_BATCH_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SameEngineStrategyKind {
    Oracle,
    SqlServer,
    ClickHouse,
}

pub(super) fn same_engine_strategy(kind: &ConnType) -> Option<SameEngineStrategyKind> {
    match kind {
        ConnType::Oracle => Some(SameEngineStrategyKind::Oracle),
        ConnType::SqlServer => Some(SameEngineStrategyKind::SqlServer),
        ConnType::ClickHouse => Some(SameEngineStrategyKind::ClickHouse),
        _ => None,
    }
}

pub(super) async fn migrate_same_engine(
    kind: &ConnType,
    request: same_engine::SameEngineRequest<'_>,
) -> Result<super::MigrateResult, String> {
    match same_engine_strategy(kind) {
        Some(SameEngineStrategyKind::Oracle) => {
            strategies::oracle::migrate_same_engine(request).await
        }
        Some(SameEngineStrategyKind::SqlServer) => {
            strategies::sqlserver::migrate_same_engine(request).await
        }
        Some(SameEngineStrategyKind::ClickHouse) => {
            strategies::clickhouse::migrate_same_engine(request).await
        }
        None => Err("源连接类型不支持迁移".into()),
    }
}

pub(super) fn migration_source_strategy(kind: &ConnType) -> MigrationDbStrategy {
    match kind {
        ConnType::Mysql => MigrationDbStrategy::Mysql,
        ConnType::Mariadb => MigrationDbStrategy::MariaDb,
        ConnType::Tidb => MigrationDbStrategy::TiDb,
        ConnType::OceanBase => MigrationDbStrategy::OceanBase,
        ConnType::Postgres => MigrationDbStrategy::Postgres,
        ConnType::KingBase => MigrationDbStrategy::KingBase,
        ConnType::OpenGauss => MigrationDbStrategy::OpenGauss,
        ConnType::Sqlite => MigrationDbStrategy::Sqlite,
        ConnType::Duckdb => MigrationDbStrategy::Duckdb,
        ConnType::Oracle => MigrationDbStrategy::Oracle,
        ConnType::SqlServer => MigrationDbStrategy::SqlServer,
        ConnType::ClickHouse => MigrationDbStrategy::ClickHouse,
        ConnType::Local | ConnType::Ssh | ConnType::Redis | ConnType::Mongodb => {
            MigrationDbStrategy::Unsupported
        }
    }
}

pub(super) fn migration_target_strategy(kind: &ConnType) -> MigrationDbStrategy {
    migration_source_strategy(kind)
}

pub(super) fn migration_route_class(source: &ConnType, target: &ConnType) -> &'static str {
    let supported = |kind: &ConnType| {
        matches!(
            kind,
            ConnType::Mysql
                | ConnType::Mariadb
                | ConnType::Tidb
                | ConnType::OceanBase
                | ConnType::Postgres
                | ConnType::KingBase
                | ConnType::OpenGauss
                | ConnType::Sqlite
                | ConnType::Duckdb
                | ConnType::Oracle
                | ConnType::SqlServer
                | ConnType::ClickHouse
        )
    };
    let mysql = |kind: &ConnType| {
        matches!(
            kind,
            ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
        )
    };
    let stream_source = |kind: &ConnType| {
        matches!(
            kind,
            ConnType::Mysql
                | ConnType::Mariadb
                | ConnType::Tidb
                | ConnType::OceanBase
                | ConnType::Postgres
                | ConnType::KingBase
                | ConnType::OpenGauss
                | ConnType::Sqlite
        )
    };

    if !supported(source) {
        "unsupported-source"
    } else if !supported(target) {
        "unsupported-target"
    } else if source == target
        && matches!(
            source,
            ConnType::Oracle | ConnType::SqlServer | ConnType::ClickHouse
        )
    {
        "same-engine-special"
    } else if mysql(source) && mysql(target) {
        "mysql-pair-preflight"
    } else if stream_source(source) && stream_source(target) {
        "stream-eligible"
    } else {
        "general-buffered"
    }
}

pub(super) fn migration_stream_pair_eligible(
    source: &ConnType,
    target: &ConnType,
    _has_column_map: bool,
    do_data: bool,
    strategy: &str,
) -> bool {
    let mysql_source = matches!(
        source,
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
    );
    let mysql_target = matches!(
        target,
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
    );
    (do_data || (mysql_source && mysql_target))
        && matches!(strategy, "replace" | "truncate" | "append" | "skip")
        && is_sql_engine(source)
        && is_sql_engine(target)
}

pub(super) fn migration_shadow_stream_pair_eligible(
    source: &ConnType,
    target: &ConnType,
    strategy: &str,
    do_data: bool,
    same_connection: bool,
) -> bool {
    if !do_data || strategy != "shadow" || same_connection {
        return false;
    }
    let mysql_family = |kind: &ConnType| {
        matches!(
            kind,
            ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
        )
    };
    if mysql_family(source) && mysql_family(target) {
        return false;
    }
    let stream_engine = |kind: &ConnType| {
        matches!(
            kind,
            ConnType::Mysql
                | ConnType::Mariadb
                | ConnType::Tidb
                | ConnType::OceanBase
                | ConnType::Postgres
                | ConnType::KingBase
                | ConnType::OpenGauss
                | ConnType::Sqlite
        )
    };
    stream_engine(source) && stream_engine(target)
}

pub(super) fn select_migration_stream_columns(
    source_names: &[String],
    source_types: &[String],
    selected_names: Option<&[String]>,
) -> Result<(Vec<String>, Vec<String>), String> {
    let Some(selected_names) = selected_names else {
        if source_names.len() != source_types.len() {
            return Err("源字段名称和类型数量不一致，已拒绝迁移".into());
        }
        return Ok((source_names.to_vec(), source_types.to_vec()));
    };

    let mut names = Vec::with_capacity(selected_names.len());
    let mut types = Vec::with_capacity(selected_names.len());
    for selected in selected_names {
        let index = source_names
            .iter()
            .position(|name| name == selected)
            .ok_or_else(|| format!("迁移映射的源字段不存在: {selected}"))?;
        let data_type = source_types
            .get(index)
            .ok_or_else(|| format!("源字段类型元数据缺失: {selected}"))?;
        names.push(selected.clone());
        types.push(data_type.clone());
    }
    Ok((names, types))
}

pub(super) fn migration_source_where_sql(where_sql: &str, do_data: bool) -> String {
    if do_data {
        return where_sql.to_string();
    }
    let predicate = where_sql
        .trim()
        .strip_prefix("WHERE")
        .map(str::trim)
        .unwrap_or_default();
    if predicate.is_empty() {
        " WHERE 1=0".to_string()
    } else {
        format!(" WHERE ({predicate}) AND 1=0")
    }
}

#[cfg(test)]
mod same_engine_dispatch_tests {
    use super::{same_engine_strategy, SameEngineStrategyKind};
    use crate::models::ConnType;

    #[test]
    fn same_engine_dispatch_selects_only_the_three_special_engines() {
        let cases = [
            (ConnType::Local, None),
            (ConnType::Ssh, None),
            (ConnType::Mysql, None),
            (ConnType::Postgres, None),
            (ConnType::Sqlite, None),
            (ConnType::Redis, None),
            (ConnType::Tidb, None),
            (ConnType::OceanBase, None),
            (ConnType::Mariadb, None),
            (ConnType::KingBase, None),
            (ConnType::OpenGauss, None),
            (
                ConnType::ClickHouse,
                Some(SameEngineStrategyKind::ClickHouse),
            ),
            (ConnType::Mongodb, None),
            (ConnType::Duckdb, None),
            (ConnType::SqlServer, Some(SameEngineStrategyKind::SqlServer)),
            (ConnType::Oracle, Some(SameEngineStrategyKind::Oracle)),
        ];
        for (kind, expected) in cases {
            assert_eq!(same_engine_strategy(&kind), expected, "{kind:?}");
        }
    }
}

#[cfg(test)]
mod stream_mapping_tests {
    use super::{
        bounded_migration_row_chunks, migration_shadow_stream_pair_eligible,
        migration_source_where_sql, migration_stream_pair_eligible,
        select_migration_stream_columns,
    };
    use crate::models::ConnType;

    #[test]
    fn buffered_migration_batches_obey_byte_limit_and_keep_large_rows_whole() {
        let rows = vec![
            vec![Some("1234".to_string())],
            vec![Some("5678".to_string())],
            vec![Some("oversized-row".to_string())],
            vec![Some("last".to_string())],
        ];
        let row_overhead = std::mem::size_of::<Option<String>>();
        let batches =
            bounded_migration_row_chunks(&rows, 10, row_overhead * 2 + 8).collect::<Vec<_>>();

        assert_eq!(
            batches.iter().map(|batch| batch.len()).collect::<Vec<_>>(),
            [2, 1, 1]
        );
        assert_eq!(batches[1][0][0].as_deref(), Some("oversized-row"));
        assert_eq!(batches[2][0][0].as_deref(), Some("last"));
    }

    #[test]
    fn conventional_data_only_mapping_uses_the_stream_path() {
        for (source, target) in [
            (ConnType::Mysql, ConnType::Sqlite),
            (ConnType::Postgres, ConnType::Mysql),
            (ConnType::Sqlite, ConnType::Postgres),
        ] {
            assert!(migration_stream_pair_eligible(
                &source, &target, true, true, "append"
            ));
        }
    }

    #[test]
    fn mapping_does_not_enable_streaming_for_structure_or_atomic_strategies() {
        assert!(!migration_stream_pair_eligible(
            &ConnType::Mysql,
            &ConnType::Postgres,
            true,
            false,
            "replace"
        ));
        for strategy in ["mirror", "shadow"] {
            assert!(!migration_stream_pair_eligible(
                &ConnType::Mysql,
                &ConnType::Postgres,
                true,
                true,
                strategy
            ));
        }
    }

    #[test]
    fn shadow_streams_only_between_supported_sqlx_engines() {
        let supported = [
            ConnType::Mysql,
            ConnType::Mariadb,
            ConnType::Tidb,
            ConnType::OceanBase,
            ConnType::Postgres,
            ConnType::KingBase,
            ConnType::OpenGauss,
            ConnType::Sqlite,
        ];
        let mysql_family = |kind: &ConnType| {
            matches!(
                kind,
                ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
            )
        };
        for source in &supported {
            for target in &supported {
                let expected = !(mysql_family(source) && mysql_family(target));
                assert_eq!(
                    migration_shadow_stream_pair_eligible(source, target, "shadow", true, false),
                    expected,
                    "{source:?} -> {target:?}"
                );
            }
        }
        for unsupported in [
            ConnType::Duckdb,
            ConnType::Oracle,
            ConnType::SqlServer,
            ConnType::ClickHouse,
            ConnType::Redis,
            ConnType::Mongodb,
        ] {
            assert!(!migration_shadow_stream_pair_eligible(
                &unsupported,
                &ConnType::Mysql,
                "mirror",
                true,
                false
            ));
            assert!(!migration_shadow_stream_pair_eligible(
                &ConnType::Mysql,
                &unsupported,
                "shadow",
                true,
                false
            ));
        }
        assert!(!migration_shadow_stream_pair_eligible(
            &ConnType::Mysql,
            &ConnType::Postgres,
            "append",
            true,
            false
        ));
        assert!(!migration_shadow_stream_pair_eligible(
            &ConnType::Mysql,
            &ConnType::Postgres,
            "mirror",
            false,
            false
        ));
        assert!(!migration_shadow_stream_pair_eligible(
            &ConnType::Sqlite,
            &ConnType::Sqlite,
            "shadow",
            true,
            true
        ));
    }

    #[test]
    fn mapped_columns_keep_user_order_and_source_types() {
        let source_names = vec!["id".to_string(), "label".to_string(), "amount".to_string()];
        let source_types = vec![
            "INTEGER".to_string(),
            "ENUM".to_string(),
            "DECIMAL".to_string(),
        ];
        let selected = vec!["amount".to_string(), "label".to_string()];

        assert_eq!(
            select_migration_stream_columns(&source_names, &source_types, Some(&selected)).unwrap(),
            (
                vec!["amount".to_string(), "label".to_string()],
                vec!["DECIMAL".to_string(), "ENUM".to_string()]
            )
        );
    }

    #[test]
    fn mapped_columns_reject_missing_source_metadata() {
        let error = select_migration_stream_columns(
            &["id".to_string()],
            &["INTEGER".to_string()],
            Some(&["missing".to_string()]),
        )
        .unwrap_err();
        assert!(error.contains("源字段"));
    }

    #[test]
    fn structure_only_source_query_returns_no_rows_without_changing_metadata_projection() {
        assert_eq!(migration_source_where_sql("", false), " WHERE 1=0");
        assert_eq!(
            migration_source_where_sql(" WHERE enabled = 1 OR pinned = 1", false),
            " WHERE (enabled = 1 OR pinned = 1) AND 1=0"
        );
        assert_eq!(
            migration_source_where_sql(" WHERE enabled = 1", true),
            " WHERE enabled = 1"
        );
    }
}

fn is_sql_engine(kind: &ConnType) -> bool {
    matches!(
        kind,
        ConnType::Mysql
            | ConnType::Mariadb
            | ConnType::Tidb
            | ConnType::OceanBase
            | ConnType::Postgres
            | ConnType::KingBase
            | ConnType::OpenGauss
            | ConnType::Sqlite
    )
}
