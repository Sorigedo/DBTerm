mod mysql;
mod strategy;

#[cfg(test)]
mod strategy_tests;

pub(in crate::commands::db_extra) use strategy::{strategy_for_pair, VerificationStrategy};

pub(in crate::commands::db_extra) async fn verify_mysql_pair(
    src_cfg: &crate::models::ConnConfig,
    src_pwd: Option<&str>,
    src_schema: &str,
    src_table: &str,
    dst_cfg: &crate::models::ConnConfig,
    dst_pwd: Option<&str>,
    dst_schema: &str,
    dst_table: &str,
) -> Result<super::super::VerifyTableResult, String> {
    mysql::verify_table(
        src_cfg, src_pwd, src_schema, src_table, dst_cfg, dst_pwd, dst_schema, dst_table,
    )
    .await
}

#[cfg(test)]
pub(in crate::commands::db_extra) async fn begin_mysql_snapshot(
    conn: &mut sqlx::mysql::MySqlConnection,
) -> Result<(), String> {
    mysql::begin_snapshot(conn).await
}
