use super::super::super::tag_sql;
use super::super::super::*;

pub(super) async fn process_list(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<Vec<ProcessEntry>, String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let rows = sqlx::query(
        "SELECT pid, usename, client_addr, datname, state, \
                EXTRACT(EPOCH FROM (now() - query_start))::bigint, \
                state_change::text, query \
         FROM pg_stat_activity \
         WHERE pid != pg_backend_pid() \
         ORDER BY pid",
    )
    .fetch_all(&mut conn)
    .await
    .map_err(|error| format!("获取进程列表失败: {error}"))?;

    Ok(rows
        .iter()
        .filter_map(|row| {
            let process_id = row
                .try_get::<i32, _>(0)
                .map(|value| value as u64)
                .unwrap_or(0);
            let user = row
                .try_get::<Option<String>, _>(1)
                .ok()
                .flatten()
                .unwrap_or_default();
            let host = row
                .try_get::<Option<String>, _>(2)
                .ok()
                .flatten()
                .unwrap_or_else(|| "local".to_string());
            let database = row
                .try_get::<Option<String>, _>(3)
                .ok()
                .flatten()
                .unwrap_or_default();
            let state = row
                .try_get::<Option<String>, _>(4)
                .ok()
                .flatten()
                .unwrap_or_default();
            let time_secs = row
                .try_get::<Option<i64>, _>(5)
                .ok()
                .flatten()
                .map(|value| value.max(0) as u64)
                .unwrap_or(0);
            let state_change = row
                .try_get::<Option<String>, _>(6)
                .ok()
                .flatten()
                .unwrap_or_default();
            let info = row.try_get::<Option<String>, _>(7).ok().flatten();
            Some(ProcessEntry {
                process_id,
                user,
                host,
                database,
                command: state_change,
                time_secs,
                state,
                info,
            })
        })
        .collect())
}

pub(super) async fn kill_process(
    config: &ConnConfig,
    password: Option<&str>,
    process_id: u64,
) -> Result<(), String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    // pg_cancel_backend 接受 int4，用参数绑定
    let row = sqlx::query(&tag_sql("SELECT pg_cancel_backend($1::int4)"))
        .bind(process_id as i64)
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("取消查询失败: {error}"))?;
    let ok = row.try_get::<bool, _>(0).unwrap_or(false);
    if !ok {
        return Err(format!("进程 {process_id} 不存在或无权限取消"));
    }
    Ok(())
}

pub(super) async fn terminate_process(
    config: &ConnConfig,
    password: Option<&str>,
    process_id: u64,
) -> Result<(), String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let row = sqlx::query(&tag_sql("SELECT pg_terminate_backend($1::int4)"))
        .bind(process_id as i64)
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("强制断开失败: {error}"))?;
    let ok = row.try_get::<bool, _>(0).unwrap_or(false);
    if !ok {
        return Err(format!("进程 {process_id} 不存在或无权限终止"));
    }
    Ok(())
}
