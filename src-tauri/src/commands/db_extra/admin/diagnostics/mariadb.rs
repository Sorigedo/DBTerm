use super::super::super::*;

pub(super) async fn list_users(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<Vec<UserEntry>, String> {
    // MariaDB 从 mysql.global_priv 的 JSON 读取锁定状态。
    super::mysql::list_users_with_sql(
        config,
        password,
        "SELECT u.User, u.Host, u.plugin, u.password_expired, \
                COALESCE(JSON_VALUE(gp.Priv, '$.account_locked'), 'false') AS account_locked, \
                u.Super_priv \
         FROM mysql.user u \
         LEFT JOIN mysql.global_priv gp ON gp.User = u.User AND gp.Host = u.Host \
         ORDER BY u.User, u.Host",
    )
    .await
}
