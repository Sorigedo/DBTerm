use super::super::super::tag_sql;
use super::super::super::*;

pub(super) async fn process_list(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<Vec<ProcessEntry>, String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let rows = sqlx::query("SHOW FULL PROCESSLIST")
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("获取进程列表失败: {error}"))?;

    Ok(rows
        .iter()
        .filter_map(|row| {
            // SHOW FULL PROCESSLIST 列顺序: Id, User, Host, db, Command, Time, State, Info
            let process_id = row
                .try_get::<u64, _>("Id")
                .or_else(|_| row.try_get::<i64, _>("Id").map(|value| value as u64))
                .unwrap_or(0);
            let user = row.try_get::<String, _>("User").unwrap_or_default();
            let host = row.try_get::<String, _>("Host").unwrap_or_default();
            let database = row
                .try_get::<Option<String>, _>("db")
                .ok()
                .flatten()
                .unwrap_or_default();
            let command = row.try_get::<String, _>("Command").unwrap_or_default();
            let time_secs = row
                .try_get::<u64, _>("Time")
                .or_else(|_| row.try_get::<i64, _>("Time").map(|value| value as u64))
                .unwrap_or(0);
            let state = row
                .try_get::<Option<String>, _>("State")
                .ok()
                .flatten()
                .unwrap_or_default();
            let info = row.try_get::<Option<String>, _>("Info").ok().flatten();
            Some(ProcessEntry {
                process_id,
                user,
                host,
                database,
                command,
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
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    // process_id 来自服务端，用字面量拼接（不是用户输入的字符串，无注入风险）
    sqlx::query(&tag_sql(&format!("KILL QUERY {process_id}")))
        .execute(&mut conn)
        .await
        .map_err(|error| format!("终止进程失败: {error}"))?;
    Ok(())
}
