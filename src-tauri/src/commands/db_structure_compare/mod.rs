use crate::models::ConnType;

pub(super) mod mysql;
#[path = "snapshot.rs"]
pub(super) mod snapshot;

pub(super) async fn database_definition(
    src: &crate::models::ConnConfig,
    src_password: Option<&str>,
    src_schema: &str,
    dst: &crate::models::ConnConfig,
    dst_password: Option<&str>,
    dst_schema: &str,
) -> Result<super::DatabaseDefinitionDiff, String> {
    match strategy_for(&src.conn_type) {
        Some(StructureCompareStrategy::Mysql) => {
            mysql::database_definition(src, src_password, src_schema, dst, dst_password, dst_schema)
                .await
        }
        None => ensure_complete_strategy(&src.conn_type).and_then(|_| unreachable!()),
    }
}

pub(super) async fn structure_diff(
    src_id: &str,
    src: &crate::models::ConnConfig,
    src_password: Option<&str>,
    src_schema: &str,
    src_table: &str,
    dst_id: &str,
    dst: &crate::models::ConnConfig,
    dst_password: Option<&str>,
    dst_schema: &str,
    dst_table: &str,
    ss_pool: &super::SsPool,
    registry: &super::DriverRegistry,
) -> Result<super::StructureDiff, String> {
    match (strategy_for(&src.conn_type), strategy_for(&dst.conn_type)) {
        (Some(StructureCompareStrategy::Mysql), Some(StructureCompareStrategy::Mysql)) => {
            mysql::structure_diff(
                src_id,
                src,
                src_password,
                src_schema,
                src_table,
                dst_id,
                dst,
                dst_password,
                dst_schema,
                dst_table,
                ss_pool,
                registry,
            )
            .await
        }
        _ => ensure_complete_strategy(&src.conn_type).and_then(|_| unreachable!()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StructureCompareStrategy {
    Mysql,
}

fn strategy_for(conn_type: &ConnType) -> Option<StructureCompareStrategy> {
    match conn_type {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
            Some(StructureCompareStrategy::Mysql)
        }
        ConnType::Postgres
        | ConnType::KingBase
        | ConnType::OpenGauss
        | ConnType::Sqlite
        | ConnType::Duckdb
        | ConnType::Oracle
        | ConnType::SqlServer
        | ConnType::ClickHouse
        | ConnType::Redis
        | ConnType::Mongodb
        | ConnType::Local
        | ConnType::Ssh => None,
    }
}

pub(super) fn ensure_complete_strategy(conn_type: &ConnType) -> Result<(), String> {
    if strategy_for(conn_type).is_some() {
        Ok(())
    } else {
        Err("此引擎尚未实现完整结构比对（索引、约束、生成列、注释及表选项），已拒绝显示为完全一致或生成不完整同步 SQL".into())
    }
}

pub(super) fn validate_structure_pair(source: &ConnType, target: &ConnType) -> Result<(), String> {
    let family = |kind: &ConnType| match kind {
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => 1,
        ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => 2,
        ConnType::Oracle => 3,
        ConnType::SqlServer => 4,
        ConnType::ClickHouse => 5,
        ConnType::Sqlite
        | ConnType::Duckdb
        | ConnType::Redis
        | ConnType::Mongodb
        | ConnType::Local
        | ConnType::Ssh => 0,
    };
    let source_family = family(source);
    let target_family = family(target);
    if source_family == 0 {
        return Err("此连接类型不支持结构对比".into());
    }
    if source_family != target_family {
        return Err("源连接与目标连接类型不兼容（结构对比需同族数据库）".into());
    }
    ensure_complete_strategy(source)
}

#[cfg(test)]
mod tests {
    use crate::models::ConnType;

    use super::{strategy_for, StructureCompareStrategy};

    #[test]
    fn selector_routes_only_the_mysql_family_to_complete_structure_comparison() {
        let cases = [
            (ConnType::Mysql, Some(StructureCompareStrategy::Mysql)),
            (ConnType::Mariadb, Some(StructureCompareStrategy::Mysql)),
            (ConnType::Tidb, Some(StructureCompareStrategy::Mysql)),
            (ConnType::OceanBase, Some(StructureCompareStrategy::Mysql)),
            (ConnType::Postgres, None),
            (ConnType::KingBase, None),
            (ConnType::OpenGauss, None),
            (ConnType::Sqlite, None),
            (ConnType::Duckdb, None),
            (ConnType::Oracle, None),
            (ConnType::SqlServer, None),
            (ConnType::ClickHouse, None),
            (ConnType::Redis, None),
            (ConnType::Mongodb, None),
            (ConnType::Local, None),
            (ConnType::Ssh, None),
        ];

        for (conn_type, expected) in cases {
            assert_eq!(strategy_for(&conn_type), expected, "{conn_type:?}");
        }
    }

    #[test]
    fn pair_validation_preserves_source_then_family_then_support_error_precedence() {
        assert_eq!(
            super::validate_structure_pair(&ConnType::Postgres, &ConnType::OpenGauss).unwrap_err(),
            "此引擎尚未实现完整结构比对（索引、约束、生成列、注释及表选项），已拒绝显示为完全一致或生成不完整同步 SQL"
        );
        assert_eq!(
            super::validate_structure_pair(&ConnType::Postgres, &ConnType::Mysql).unwrap_err(),
            "源连接与目标连接类型不兼容（结构对比需同族数据库）"
        );
        assert_eq!(
            super::validate_structure_pair(&ConnType::Local, &ConnType::Mysql).unwrap_err(),
            "此连接类型不支持结构对比"
        );
        assert_eq!(
            super::validate_structure_pair(&ConnType::Mysql, &ConnType::Oracle).unwrap_err(),
            "源连接与目标连接类型不兼容（结构对比需同族数据库）"
        );
    }
}
