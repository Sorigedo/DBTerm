use super::super::super::*;

pub(super) async fn create_user(
    config: &ConnConfig,
    password: Option<&str>,
    username: &str,
    host: &str,
    new_password: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let sql = format!(
        "CREATE USER '{}' @ '{}' IDENTIFIED BY '{}'",
        username.replace('\'', "\\'"),
        host.replace('\'', "\\'"),
        new_password.replace('\'', "\\'")
    );
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|e| format!("{e}"))?;
    Ok(())
}

pub(super) async fn drop_user(
    config: &ConnConfig,
    password: Option<&str>,
    username: &str,
    host: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let sql = format!(
        "DROP USER IF EXISTS '{}'@'{}'",
        username.replace('\'', "\\'"),
        host.replace('\'', "\\'")
    );
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|e| format!("{e}"))?;
    Ok(())
}

pub(super) async fn grant_privilege(
    config: &ConnConfig,
    password: Option<&str>,
    username: &str,
    host: &str,
    privilege: &str,
    target: &str,
    with_grant: bool,
) -> Result<String, String> {
    let sql = format!(
        "GRANT {} ON {} TO '{}'@'{}'{}",
        privilege,
        target,
        username.replace('\'', "\\'"),
        host.replace('\'', "\\'"),
        if with_grant { " WITH GRANT OPTION" } else { "" },
    );
    apply_privilege_sql(config, password, &sql).await?;
    Ok(sql)
}

pub(super) async fn set_user_lock(
    config: &ConnConfig,
    password: Option<&str>,
    username: &str,
    host: &str,
    locked: bool,
) -> Result<(), String> {
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let sql = set_user_lock_sql(username, host, locked);
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|e| format!("{e}"))?;
    Ok(())
}

pub(super) fn set_user_lock_sql(username: &str, host: &str, locked: bool) -> String {
    format!(
        "ALTER USER '{}'@'{}' ACCOUNT {}",
        username.replace('\'', "\\'"),
        host.replace('\'', "\\'"),
        if locked { "LOCK" } else { "UNLOCK" },
    )
}

pub(super) async fn revoke_privilege(
    config: &ConnConfig,
    password: Option<&str>,
    username: &str,
    host: &str,
    privilege: &str,
    target: &str,
) -> Result<String, String> {
    let sql = format!(
        "REVOKE {} ON {} FROM '{}'@'{}'",
        privilege,
        target,
        username.replace('\'', "\\'"),
        host.replace('\'', "\\'"),
    );
    apply_privilege_sql(config, password, &sql).await?;
    Ok(sql)
}

pub(super) async fn change_password(
    config: &ConnConfig,
    password: Option<&str>,
    username: &str,
    host: &str,
    new_password: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let sql = format!(
        "ALTER USER '{}'@'{}' IDENTIFIED BY '{}'",
        username.replace('\'', "\\'"),
        host.replace('\'', "\\'"),
        new_password.replace('\'', "\\'"),
    );
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|e| format!("{e}"))?;
    Ok(())
}

pub(super) async fn apply_privilege_sql(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    sqlx::query(sql)
        .execute(&mut conn)
        .await
        .map_err(|e| format!("{e}"))?;
    Ok(())
}
