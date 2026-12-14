use super::super::super::*;

pub(super) async fn create_user(
    config: &ConnConfig,
    password: Option<&str>,
    username: &str,
    new_password: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let sql = format!(
        "CREATE ROLE {} WITH LOGIN PASSWORD '{}'",
        q_dq(username),
        new_password.replace('\'', "''")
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
) -> Result<(), String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let sql = format!("DROP ROLE IF EXISTS {}", q_dq(username));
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
    privilege: &str,
    target: &str,
    with_grant: bool,
) -> Result<String, String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let sql = format!(
        "GRANT {} ON {} TO {}{}",
        privilege,
        target,
        q_dq(username),
        if with_grant { " WITH GRANT OPTION" } else { "" }
    );
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|e| format!("{e}"))?;
    Ok(sql)
}

pub(super) async fn set_user_lock(
    config: &ConnConfig,
    password: Option<&str>,
    username: &str,
    locked: bool,
) -> Result<(), String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let sql = set_user_lock_sql(username, locked);
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|e| format!("{e}"))?;
    Ok(())
}

pub(super) fn set_user_lock_sql(username: &str, locked: bool) -> String {
    format!(
        "ALTER ROLE {} {}",
        q_dq(username),
        if locked { "NOLOGIN" } else { "LOGIN" }
    )
}

pub(super) async fn revoke_privilege(
    config: &ConnConfig,
    password: Option<&str>,
    username: &str,
    privilege: &str,
    target: &str,
) -> Result<String, String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let sql = format!("REVOKE {} ON {} FROM {}", privilege, target, q_dq(username));
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|e| format!("{e}"))?;
    Ok(sql)
}

pub(super) async fn change_password(
    config: &ConnConfig,
    password: Option<&str>,
    username: &str,
    new_password: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let sql = format!(
        "ALTER ROLE {} WITH PASSWORD '{}'",
        q_dq(username),
        new_password.replace('\'', "''"),
    );
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|e| format!("{e}"))?;
    Ok(())
}
