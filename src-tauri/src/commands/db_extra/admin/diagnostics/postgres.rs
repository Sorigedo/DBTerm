use super::super::super::*;

pub(super) async fn explain(
    config: &ConnConfig,
    password: Option<&str>,
    sql_text: &str,
) -> Result<Vec<ExplainRow>, String> {
    use sqlx::Row;
    let (mut conn, _t) = pg_connect(config, password).await?;
    let explain_sql = format!("EXPLAIN ANALYZE {}", sql_text.trim());
    let rows = sqlx::query(&tag_sql(&explain_sql))
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("EXPLAIN ANALYZE 执行失败: {e}"))?;
    let lines: Vec<String> = rows
        .iter()
        .map(|r| r.try_get::<String, _>(0).unwrap_or_default())
        .collect();
    // PG EXPLAIN 返回文本行，包装成单行 ExplainRow（每行一条记录）
    Ok(lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            let is_danger = line.contains("Seq Scan") || line.contains("Sort Method");
            ExplainRow {
                id: Some((i + 1).to_string()),
                select_type: None,
                table: None,
                partitions: None,
                access_type: None,
                possible_keys: None,
                key: None,
                key_len: None,
                r#ref: None,
                rows: None,
                filtered: None,
                extra: Some(line),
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
    let (mut conn, _t) = pg_connect(config, password).await?;
    let sql = format!(
        "SELECT query, calls, total_exec_time, \
                total_exec_time / NULLIF(calls, 0) AS avg_ms, \
                max_exec_time, rows, \
                shared_blks_hit, shared_blks_read \
         FROM pg_stat_statements \
         ORDER BY total_exec_time DESC \
         LIMIT {lim}"
    );
    let rows = sqlx::query(&sql)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("获取慢查询失败（需要 pg_stat_statements 扩展）: {e}"))?;
    Ok(rows
        .iter()
        .map(|r| SlowQueryEntry {
            query: r.try_get::<String, _>(0).unwrap_or_default(),
            exec_count: r.try_get::<i64, _>(1).unwrap_or(0).max(0) as u64,
            total_time_ms: r.try_get::<f64, _>(2).unwrap_or(0.0),
            avg_time_ms: r.try_get::<Option<f64>, _>(3).ok().flatten().unwrap_or(0.0),
            max_time_ms: r.try_get::<f64, _>(4).unwrap_or(0.0),
            rows_sent: r.try_get::<i64, _>(5).unwrap_or(0).max(0) as u64,
            rows_examined: 0,
            shared_blks_hit: Some(r.try_get::<i64, _>(6).unwrap_or(0).max(0) as u64),
            shared_blks_read: Some(r.try_get::<i64, _>(7).unwrap_or(0).max(0) as u64),
        })
        .collect())
}

pub(super) async fn list_users(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<Vec<UserEntry>, String> {
    use sqlx::Row;
    let (mut conn, _t) = pg_connect(config, password).await?;
    let rows = sqlx::query(
        "SELECT rolname, rolsuper, rolcanlogin, \
                COALESCE((SELECT array_to_string(array_agg(privilege_type || ' ON ' || table_schema || '.' || table_name), '; ') \
                          FROM information_schema.role_table_grants \
                          WHERE grantee = pg_roles.rolname LIMIT 1), '') \
         FROM pg_roles ORDER BY rolname"
    ).fetch_all(&mut conn).await
     .map_err(|e| format!("获取用户列表失败: {e}"))?;
    Ok(rows
        .iter()
        .map(|r| {
            let name: String = r.try_get(0).unwrap_or_default();
            let super_priv: bool = r.try_get(1).unwrap_or(false);
            let can_login: bool = r.try_get(2).unwrap_or(false);
            let grant_str: String = r.try_get(3).unwrap_or_default();
            let grants = if grant_str.is_empty() {
                vec![]
            } else {
                vec![grant_str]
            };
            UserEntry {
                name,
                host: String::new(),
                auth_plugin: String::new(),
                password_expired: false,
                account_locked: !can_login,
                super_priv,
                grants,
            }
        })
        .collect())
}

pub(super) async fn health_check(
    config: &ConnConfig,
    password: Option<&str>,
    schema: String,
) -> Result<Vec<HealthItem>, String> {
    let mut items: Vec<HealthItem> = Vec::new();
    use sqlx::Row;
    let (mut conn, _t) = pg_connect(config, password).await?;
    let schema_name = if schema.is_empty() { "public" } else { &schema };

    // 1. 无主键表
    if let Ok(rows) = sqlx::query(
        "SELECT tablename FROM pg_tables t \
         WHERE schemaname = $1 \
           AND NOT EXISTS ( \
             SELECT 1 FROM pg_constraint c \
             JOIN pg_class cl ON cl.oid = c.conrelid \
             WHERE cl.relname = t.tablename \
               AND c.contype = 'p' \
           )",
    )
    .bind(schema_name)
    .fetch_all(&mut conn)
    .await
    {
        let names: Vec<String> = rows
            .iter()
            .filter_map(|r| r.try_get::<String, _>(0).ok())
            .collect();
        items.push(HealthItem {
            category: "结构".into(),
            name: "无主键表".into(),
            status: if names.is_empty() { "ok" } else { "warn" }.into(),
            detail: if names.is_empty() {
                "全部表均有主键".into()
            } else {
                format!("发现 {} 张无主键表: {}", names.len(), names.join(", "))
            },
            suggestion: "为无主键表添加主键".into(),
        });
    }

    // 2. 表膨胀（dead_tup_ratio > 20%）
    if let Ok(rows) = sqlx::query(
        "SELECT relname, n_dead_tup, n_live_tup FROM pg_stat_user_tables \
         WHERE schemaname = $1 AND n_live_tup > 0 \
           AND n_dead_tup::float / (n_live_tup + n_dead_tup) > 0.2 \
         ORDER BY n_dead_tup DESC LIMIT 10",
    )
    .bind(schema_name)
    .fetch_all(&mut conn)
    .await
    {
        let bloat: Vec<String> = rows
            .iter()
            .map(|r| {
                let name: String = r.try_get(0).unwrap_or_default();
                let dead: i64 = r.try_get(1).unwrap_or(0);
                let live: i64 = r.try_get(2).unwrap_or(1);
                format!("{} ({}%)", name, dead * 100 / (live + dead).max(1))
            })
            .collect();
        items.push(HealthItem {
            category: "性能".into(),
            name: "表膨胀 (dead tuples >20%)".into(),
            status: if bloat.is_empty() { "ok" } else { "warn" }.into(),
            detail: if bloat.is_empty() {
                "无膨胀表".into()
            } else {
                format!("发现 {} 张膨胀表: {}", bloat.len(), bloat.join(", "))
            },
            suggestion: "对膨胀表执行 VACUUM ANALYZE 或 VACUUM FULL".into(),
        });
    }

    // 3. 长事务
    if let Ok(row) = sqlx::query(
        "SELECT COUNT(*) FROM pg_stat_activity \
         WHERE state = 'active' AND query_start < NOW() - INTERVAL '60 seconds' \
           AND pid <> pg_backend_pid()",
    )
    .fetch_one(&mut conn)
    .await
    {
        let cnt: i64 = row.try_get(0).unwrap_or(0);
        items.push(HealthItem {
            category: "事务".into(),
            name: "长事务 (>60s)".into(),
            status: if cnt == 0 { "ok" } else { "warn" }.into(),
            detail: if cnt == 0 {
                "无长事务".into()
            } else {
                format!("发现 {cnt} 个运行超 60 秒的查询")
            },
            suggestion: "使用 pg_terminate_backend() 终止长事务".into(),
        });
    }

    // 4. 连接使用率
    if let Ok(row) = sqlx::query(
        "SELECT numbackends, \
                (SELECT setting::int FROM pg_settings WHERE name = 'max_connections') \
         FROM pg_stat_database WHERE datname = current_database()",
    )
    .fetch_one(&mut conn)
    .await
    {
        let cur: i64 = row.try_get(0).unwrap_or(0);
        let max: i64 = row.try_get(1).unwrap_or(100);
        let pct = cur * 100 / max.max(1);
        let status = if pct < 70 {
            "ok"
        } else if pct < 90 {
            "warn"
        } else {
            "error"
        };
        items.push(HealthItem {
            category: "连接".into(),
            name: "连接使用率".into(),
            status: status.into(),
            detail: format!("当前连接 {cur} / 最大 {max} ({pct}%)"),
            suggestion: "连接数超 90% 时使用 PgBouncer 等连接池".into(),
        });
    }

    Ok(items)
}
