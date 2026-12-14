use super::super::super::*;

pub(super) async fn explain(
    config: &ConnConfig,
    password: Option<&str>,
    sql_text: &str,
) -> Result<Vec<ExplainRow>, String> {
    use sqlx::Row;
    let (mut conn, _t) = mysql_connect(config, password).await?;
    let explain_sql = format!("EXPLAIN {}", sql_text.trim());
    let rows = sqlx::query(&tag_sql(&explain_sql))
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("EXPLAIN 执行失败: {e}"))?;
    Ok(rows
        .iter()
        .map(|r| {
            let access_type = r.try_get::<Option<String>, _>("type").ok().flatten();
            let extra = r.try_get::<Option<String>, _>("Extra").ok().flatten();
            let is_danger = access_type
                .as_deref()
                .map(|t| matches!(t, "ALL" | "index"))
                .unwrap_or(false)
                || extra
                    .as_deref()
                    .map(|e| e.contains("filesort") || e.contains("temporary"))
                    .unwrap_or(false);
            ExplainRow {
                id: r
                    .try_get::<Option<i64>, _>("id")
                    .ok()
                    .flatten()
                    .map(|v| v.to_string()),
                select_type: r.try_get::<Option<String>, _>("select_type").ok().flatten(),
                table: r.try_get::<Option<String>, _>("table").ok().flatten(),
                partitions: r.try_get::<Option<String>, _>("partitions").ok().flatten(),
                access_type: access_type.clone(),
                possible_keys: r
                    .try_get::<Option<String>, _>("possible_keys")
                    .ok()
                    .flatten(),
                key: r.try_get::<Option<String>, _>("key").ok().flatten(),
                key_len: r.try_get::<Option<String>, _>("key_len").ok().flatten(),
                r#ref: r.try_get::<Option<String>, _>("ref").ok().flatten(),
                rows: r
                    .try_get::<Option<i64>, _>("rows")
                    .ok()
                    .flatten()
                    .map(|v| v.to_string()),
                filtered: r
                    .try_get::<Option<f64>, _>("filtered")
                    .ok()
                    .flatten()
                    .map(|v| format!("{v:.1}%")),
                extra: extra.clone(),
                is_danger,
            }
        })
        .collect())
}

pub(super) async fn slow_queries(
    config: &ConnConfig,
    password: Option<&str>,
    lim: u64,
) -> Result<Vec<SlowQueryEntry>, String> {
    use sqlx::Row;
    let (mut conn, _t) = mysql_connect(config, password).await?;
    // 使用 performance_schema.events_statements_summary_by_digest（5.7+ 默认开启）
    let sql = format!(
        "SELECT DIGEST_TEXT AS query, \
                COUNT_STAR AS exec_count, \
                SUM_TIMER_WAIT / 1000000000 AS total_time_ms, \
                AVG_TIMER_WAIT / 1000000000 AS avg_time_ms, \
                MAX_TIMER_WAIT / 1000000000 AS max_time_ms, \
                SUM_ROWS_SENT AS rows_sent, \
                SUM_ROWS_EXAMINED AS rows_examined \
         FROM performance_schema.events_statements_summary_by_digest \
         WHERE DIGEST_TEXT IS NOT NULL \
         ORDER BY SUM_TIMER_WAIT DESC \
         LIMIT {lim}"
    );
    let rows = sqlx::query(&sql)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("获取慢查询失败（需要 performance_schema）: {e}"))?;
    Ok(rows
        .iter()
        .map(|r| SlowQueryEntry {
            query: r.try_get::<String, _>(0).unwrap_or_default(),
            exec_count: r.try_get::<i64, _>(1).unwrap_or(0).max(0) as u64,
            total_time_ms: r.try_get::<f64, _>(2).unwrap_or(0.0),
            avg_time_ms: r.try_get::<f64, _>(3).unwrap_or(0.0),
            max_time_ms: r.try_get::<f64, _>(4).unwrap_or(0.0),
            rows_sent: r.try_get::<i64, _>(5).unwrap_or(0).max(0) as u64,
            rows_examined: r.try_get::<i64, _>(6).unwrap_or(0).max(0) as u64,
            shared_blks_hit: None,
            shared_blks_read: None,
        })
        .collect())
}

pub(super) async fn list_users(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<Vec<UserEntry>, String> {
    list_users_with_sql(
        config,
        password,
        "SELECT User, Host, plugin, password_expired, account_locked, Super_priv \
         FROM mysql.user ORDER BY User, Host",
    )
    .await
}

pub(super) async fn list_users_with_sql(
    config: &ConnConfig,
    password: Option<&str>,
    sql: &str,
) -> Result<Vec<UserEntry>, String> {
    use sqlx::Row;
    let (mut conn, _t) = mysql_connect(config, password).await?;
    let rows = match sqlx::query(sql).fetch_all(&mut conn).await {
        Ok(r) => r,
        // 读不到 mysql.user（如 1142 权限不足）：降级为仅展示当前登录账号
        Err(_) => return mysql_current_user_only(&mut conn).await,
    };

    let mut users: Vec<UserEntry> = Vec::new();
    for r in &rows {
        let name = mysql_row_str(r, 0);
        let host = mysql_row_str(r, 1);
        let auth_plugin = mysql_row_str(r, 2);
        let password_expired = mysql_row_str(r, 3);
        let account_locked = mysql_row_str(r, 4);
        let super_priv = mysql_row_str(r, 5);
        let grant_sql = format!(
            "SHOW GRANTS FOR '{}'@'{}'",
            name.replace('\'', "''"),
            host.replace('\'', "''")
        );
        let grants: Vec<String> = match sqlx::query(&grant_sql).fetch_all(&mut conn).await {
            Ok(grs) => grs
                .iter()
                .filter_map(|g| g.try_get::<String, _>(0).ok())
                .collect(),
            Err(_) => vec!["(无权限查看)".to_string()],
        };
        users.push(UserEntry {
            name,
            host,
            auth_plugin,
            password_expired: password_expired.eq_ignore_ascii_case("Y"),
            // MySQL 用 'Y'/'N'；MariaDB 的 JSON 值为 'true'/'1'
            account_locked: account_locked.eq_ignore_ascii_case("Y")
                || account_locked.eq_ignore_ascii_case("true")
                || account_locked == "1",
            super_priv: super_priv.eq_ignore_ascii_case("Y"),
            grants,
        });
    }
    Ok(users)
}

pub(super) async fn health_check(
    config: &ConnConfig,
    password: Option<&str>,
    schema: String,
) -> Result<Vec<HealthItem>, String> {
    let mut items: Vec<HealthItem> = Vec::new();
    use sqlx::Row;
    let (mut conn, _t) = mysql_connect(config, password).await?;
    let schema_name = if schema.is_empty() {
        // use current database
        let r = sqlx::query("SELECT DATABASE()")
            .fetch_one(&mut conn)
            .await
            .map_err(|e| format!("获取当前库失败: {e}"))?;
        r.try_get::<Option<String>, _>(0)
            .unwrap_or(None)
            .unwrap_or_default()
    } else {
        schema.clone()
    };

    // 1. 无主键表
    if let Ok(rows) = sqlx::query(
        "SELECT TABLE_NAME FROM information_schema.TABLES t \
         WHERE TABLE_SCHEMA = ? AND TABLE_TYPE = 'BASE TABLE' \
           AND NOT EXISTS ( \
             SELECT 1 FROM information_schema.TABLE_CONSTRAINTS c \
             WHERE c.TABLE_SCHEMA = t.TABLE_SCHEMA \
               AND c.TABLE_NAME = t.TABLE_NAME \
               AND c.CONSTRAINT_TYPE = 'PRIMARY KEY' \
           )",
    )
    .bind(&schema_name)
    .fetch_all(&mut conn)
    .await
    {
        let names: Vec<String> = rows
            .iter()
            .filter_map(|r| r.try_get::<String, _>(0).ok())
            .collect();
        let status = if names.is_empty() { "ok" } else { "warn" };
        items.push(HealthItem {
            category: "结构".into(),
            name: "无主键表".into(),
            status: status.into(),
            detail: if names.is_empty() {
                "全部表均有主键".into()
            } else {
                format!("发现 {} 张无主键表: {}", names.len(), names.join(", "))
            },
            suggestion: "为无主键表添加主键，避免行数据无法唯一定位".into(),
        });
    }

    // 2. 碎片率高 (data_free / data_length > 20%)
    if let Ok(rows) = sqlx::query(
        "SELECT TABLE_NAME, DATA_FREE, DATA_LENGTH FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = ? AND ENGINE = 'InnoDB' \
           AND DATA_LENGTH > 0 AND DATA_FREE/DATA_LENGTH > 0.2 \
         ORDER BY DATA_FREE DESC LIMIT 10",
    )
    .bind(&schema_name)
    .fetch_all(&mut conn)
    .await
    {
        let frags: Vec<String> = rows
            .iter()
            .map(|r| {
                let name: String = r.try_get(0).unwrap_or_default();
                let free: u64 = r.try_get(1).unwrap_or(0);
                let len: u64 = r.try_get(2).unwrap_or(1);
                format!("{} ({}%)", name, free * 100 / len.max(1))
            })
            .collect();
        let status = if frags.is_empty() { "ok" } else { "warn" };
        items.push(HealthItem {
            category: "性能".into(),
            name: "高碎片表".into(),
            status: status.into(),
            detail: if frags.is_empty() {
                "无高碎片表".into()
            } else {
                format!(
                    "发现 {} 张碎片率 >20% 的表: {}",
                    frags.len(),
                    frags.join(", ")
                )
            },
            suggestion: "执行 OPTIMIZE TABLE 重整表数据".into(),
        });
    }

    // 3. 长事务 (>60s)
    if let Ok(rows) = sqlx::query(
        "SELECT COUNT(*) FROM information_schema.INNODB_TRX \
         WHERE TIMESTAMPDIFF(SECOND, trx_started, NOW()) > 60",
    )
    .fetch_one(&mut conn)
    .await
    {
        let cnt: i64 = rows.try_get(0).unwrap_or(0);
        items.push(HealthItem {
            category: "事务".into(),
            name: "长事务 (>60s)".into(),
            status: if cnt == 0 { "ok" } else { "warn" }.into(),
            detail: if cnt == 0 {
                "无长事务".into()
            } else {
                format!("发现 {cnt} 个运行超 60 秒的事务")
            },
            suggestion: "检查并终止长期阻塞的事务".into(),
        });
    }

    // 4. 慢查询比例 (slow_queries / questions)
    if let Ok(row) = sqlx::query(
        "SELECT VARIABLE_VALUE FROM performance_schema.global_status \
         WHERE VARIABLE_NAME = 'Slow_queries'",
    )
    .fetch_one(&mut conn)
    .await
    {
        let slow: u64 = row
            .try_get::<String, _>(0)
            .unwrap_or_default()
            .parse()
            .unwrap_or(0);
        let status = if slow < 100 {
            "ok"
        } else if slow < 1000 {
            "warn"
        } else {
            "error"
        };
        items.push(HealthItem {
            category: "性能".into(),
            name: "慢查询数".into(),
            status: status.into(),
            detail: format!("自实例启动以来共 {slow} 次慢查询"),
            suggestion: "开启慢日志分析，为高频慢查询建索引".into(),
        });
    }

    // 5. 连接使用率
    if let Ok(row) = sqlx::query(
        "SELECT (SELECT VARIABLE_VALUE FROM performance_schema.global_status WHERE VARIABLE_NAME = 'Threads_connected'), \
                (SELECT VARIABLE_VALUE FROM performance_schema.global_variables WHERE VARIABLE_NAME = 'max_connections')",
    ).fetch_one(&mut conn).await {
        let conn_cur: u64 = row.try_get::<String, _>(0).unwrap_or_default().parse().unwrap_or(0);
        let conn_max: u64 = row.try_get::<String, _>(1).unwrap_or_default().parse().unwrap_or(100);
        let pct = conn_cur * 100 / conn_max.max(1);
        let status = if pct < 70 { "ok" } else if pct < 90 { "warn" } else { "error" };
        items.push(HealthItem {
            category:   "连接".into(),
            name:       "连接使用率".into(),
            status:     status.into(),
            detail:     format!("当前连接 {conn_cur} / 最大 {conn_max} ({pct}%)"),
            suggestion: "连接数超 90% 时应使用连接池或增大 max_connections".into(),
        });
    }

    // 6. 冗余索引（同一表有两个索引前缀相同）
    if let Ok(rows) = sqlx::query(
        "SELECT TABLE_NAME, INDEX_NAME, COLUMN_NAME \
         FROM information_schema.STATISTICS \
         WHERE TABLE_SCHEMA = ? AND SEQ_IN_INDEX = 1 \
         GROUP BY TABLE_NAME, COLUMN_NAME \
         HAVING COUNT(*) > 1 LIMIT 10",
    )
    .bind(&schema_name)
    .fetch_all(&mut conn)
    .await
    {
        let dup: Vec<String> = rows
            .iter()
            .map(|r| {
                let t: String = r.try_get(0).unwrap_or_default();
                let col: String = r.try_get(2).unwrap_or_default();
                format!("{t}.{col}")
            })
            .collect();
        let status = if dup.is_empty() { "ok" } else { "warn" };
        items.push(HealthItem {
            category: "索引".into(),
            name: "疑似冗余索引".into(),
            status: status.into(),
            detail: if dup.is_empty() {
                "未发现明显冗余索引".into()
            } else {
                format!("以下列存在多个以其为首列的索引: {}", dup.join(", "))
            },
            suggestion: "合并或删除冗余索引，降低写操作开销".into(),
        });
    }

    Ok(items)
}

fn mysql_row_str(row: &sqlx::mysql::MySqlRow, idx: usize) -> String {
    use sqlx::Row;
    row.try_get::<String, _>(idx)
        .or_else(|_| {
            row.try_get::<Vec<u8>, _>(idx)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
        })
        .unwrap_or_default()
}

async fn mysql_current_user_only(
    conn: &mut sqlx::mysql::MySqlConnection,
) -> Result<Vec<UserEntry>, String> {
    use sqlx::Row;
    let cur = sqlx::query("SELECT CURRENT_USER()")
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
    let cu: String = cur.try_get::<String, _>(0).unwrap_or_default();
    let (name, host) = match cu.split_once('@') {
        Some((u, h)) => (u.to_string(), h.to_string()),
        None => (cu.clone(), String::new()),
    };
    // SHOW GRANTS 不带 FOR 子句即为当前账号，无需 mysql.user 权限
    let grants: Vec<String> = match sqlx::query("SHOW GRANTS").fetch_all(&mut *conn).await {
        Ok(grs) => grs
            .iter()
            .filter_map(|g| g.try_get::<String, _>(0).ok())
            .collect(),
        Err(_) => vec!["(无权限查看)".to_string()],
    };
    let super_priv = grants.iter().any(|g| {
        let up = g.to_uppercase();
        up.contains("ALL PRIVILEGES ON *.*") || up.contains("SUPER")
    });
    Ok(vec![UserEntry {
        name,
        host,
        auth_plugin: String::new(),
        password_expired: false,
        account_locked: false,
        super_priv,
        grants,
    }])
}
