use crate::models::ConnType;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::commands::db_extra) enum MysqlProtocolProduct {
    Mysql,
    MariaDb,
    TiDb,
    OceanBase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::commands::db_extra) enum VerificationStrategy {
    MysqlSnapshot {
        source: MysqlProtocolProduct,
        target: MysqlProtocolProduct,
    },
    CountOnly,
}

pub(in crate::commands::db_extra) fn strategy_for_pair(
    source: &ConnType,
    target: &ConnType,
) -> VerificationStrategy {
    match (mysql_product(source), mysql_product(target)) {
        (Some(source), Some(target)) => VerificationStrategy::MysqlSnapshot { source, target },
        _ => VerificationStrategy::CountOnly,
    }
}

fn mysql_product(kind: &ConnType) -> Option<MysqlProtocolProduct> {
    match kind {
        ConnType::Mysql => Some(MysqlProtocolProduct::Mysql),
        ConnType::Mariadb => Some(MysqlProtocolProduct::MariaDb),
        ConnType::Tidb => Some(MysqlProtocolProduct::TiDb),
        ConnType::OceanBase => Some(MysqlProtocolProduct::OceanBase),
        _ => None,
    }
}
