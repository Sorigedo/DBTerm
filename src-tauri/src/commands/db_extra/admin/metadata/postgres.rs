use super::*;
use sqlx::Row;

pub(super) async fn data_dictionary(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    only: Option<&HashSet<String>>,
) -> Result<Vec<DictTable>, String> {
    let (mut conn, _t) = pg_connect(config, password).await?;
    let schema_name = if schema.is_empty() { "public" } else { schema };

    let tbl_sql = "SELECT c.relname, obj_description(c.oid) \
                   FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                   WHERE c.relkind IN ('r', 'p') AND n.nspname = $1 ORDER BY c.relname";
    let tbl_rows = sqlx::query(tbl_sql)
        .bind(schema_name)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("{e}"))?;

    let mut tables = Vec::new();
    for trow in &tbl_rows {
        let tname: String = trow.try_get(0).unwrap_or_default();
        if let Some(set) = only {
            if !set.contains(&tname) {
                continue;
            }
        }
        let tcomment: Option<String> = trow.try_get(1).unwrap_or(None);

        let col_sql =
            "SELECT c.column_name, c.data_type, c.is_nullable, '', c.column_default, '', \
                              col_description(t.oid, a.attnum) \
                       FROM information_schema.columns c \
                       JOIN pg_namespace n ON n.nspname = c.table_schema \
                       JOIN pg_class t ON t.relnamespace = n.oid AND t.relname = c.table_name \
                       JOIN pg_attribute a ON a.attrelid = t.oid AND a.attname = c.column_name \
                       WHERE c.table_schema = $1 AND c.table_name = $2 ORDER BY c.ordinal_position";
        let col_rows = sqlx::query(col_sql)
            .bind(schema_name)
            .bind(&tname)
            .fetch_all(&mut conn)
            .await
            .map_err(|e| format!("读取 PostgreSQL 列信息失败: {e}"))?;
        let columns = col_rows
            .iter()
            .map(|r| DictColumn {
                name: r.try_get(0).unwrap_or_default(),
                data_type: r.try_get(1).unwrap_or_default(),
                nullable: r
                    .try_get::<String, _>(2)
                    .unwrap_or_default()
                    .to_ascii_uppercase()
                    == "YES",
                key_type: String::new(),
                default_val: r
                    .try_get::<Option<String>, _>(4)
                    .unwrap_or(None)
                    .unwrap_or_default(),
                extra: String::new(),
                comment: r
                    .try_get::<Option<String>, _>(6)
                    .unwrap_or(None)
                    .unwrap_or_default(),
            })
            .collect();

        let idx_sql = PG_DICTIONARY_INDEX_SQL;
        let idx_rows = sqlx::query(idx_sql)
            .bind(&tname)
            .bind(schema_name)
            .fetch_all(&mut conn)
            .await
            .map_err(|e| format!("读取 PostgreSQL 索引信息失败: {e}"))?;
        let indexes = idx_rows
            .iter()
            .map(|r| DictIndex {
                name: r.try_get(0).unwrap_or_default(),
                columns: r.try_get(1).unwrap_or_default(),
                unique: r.try_get(2).unwrap_or(false),
                index_type: r.try_get(3).unwrap_or_default(),
            })
            .collect();

        tables.push(DictTable {
            name: tname,
            comment: tcomment.unwrap_or_default(),
            columns,
            indexes,
        });
    }
    Ok(tables)
}

pub(super) async fn instance_metrics(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<InstanceMetrics, String> {
    let (mut conn, _t) = pg_connect(config, password).await?;
    let xact_total: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(xact_commit + xact_rollback),0)::bigint FROM pg_stat_database",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap_or(0);
    let conns: i64 = sqlx::query_scalar("SELECT COUNT(*)::bigint FROM pg_stat_activity")
        .fetch_one(&mut conn)
        .await
        .unwrap_or(0);
    let active: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM pg_stat_activity WHERE state='active'")
            .fetch_one(&mut conn)
            .await
            .unwrap_or(0);
    let uptime: i64 =
        sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM (NOW()-pg_postmaster_start_time()))::bigint")
            .fetch_one(&mut conn)
            .await
            .unwrap_or(0);
    Ok(InstanceMetrics {
        queries: xact_total.max(0) as u64,
        connections: conns.max(0) as u64,
        threads_running: active.max(0) as u64,
        uptime_s: uptime.max(0) as u64,
        buf_pool_hit: -1.0,
        db_type: "postgres".into(),
    })
}

pub(super) async fn er_data(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<ErData, String> {
    let (mut conn, _t) = pg_connect(config, password).await?;
    let col_rows = sqlx::query(
        "SELECT c.table_name, c.column_name, c.data_type, c.is_nullable, \
         CASE WHEN pk.column_name IS NOT NULL THEN 'PRI' ELSE '' END \
         FROM information_schema.columns c \
         LEFT JOIN (\
           SELECT ku.table_name, ku.column_name \
           FROM information_schema.table_constraints tc \
           JOIN information_schema.key_column_usage ku \
             ON tc.constraint_name=ku.constraint_name AND tc.table_schema=ku.table_schema \
           WHERE tc.constraint_type='PRIMARY KEY' AND tc.table_schema=$1\
         ) pk ON c.table_name=pk.table_name AND c.column_name=pk.column_name \
         WHERE c.table_schema=$1 ORDER BY c.table_name, c.ordinal_position",
    )
    .bind(schema)
    .fetch_all(&mut conn)
    .await
    .map_err(|e| e.to_string())?;
    let mut table_map: std::collections::BTreeMap<String, Vec<ErColumn>> =
        std::collections::BTreeMap::new();
    for r in &col_rows {
        let tname: String = r.try_get(0).unwrap_or_default();
        let key_str: String = r.try_get(4).unwrap_or_default();
        let nullable_str: String = r.try_get(3).unwrap_or_default();
        table_map.entry(tname).or_default().push(ErColumn {
            name: r.try_get(1).unwrap_or_default(),
            data_type: r.try_get(2).unwrap_or_default(),
            is_pk: key_str == "PRI",
            is_nullable: nullable_str.eq_ignore_ascii_case("YES"),
        });
    }
    let tables = table_map
        .into_iter()
        .map(|(name, columns)| ErTable { name, columns })
        .collect();
    let fk_rows = sqlx::query(
        "SELECT kcu.table_name, kcu.column_name, ccu.table_name, ccu.column_name \
         FROM information_schema.referential_constraints rc \
         JOIN information_schema.key_column_usage kcu \
           ON kcu.constraint_name=rc.constraint_name AND kcu.constraint_schema=rc.constraint_schema \
         JOIN information_schema.constraint_column_usage ccu \
           ON ccu.constraint_name=rc.unique_constraint_name \
           AND ccu.constraint_schema=rc.unique_constraint_schema \
         WHERE rc.constraint_schema=$1")
        .bind(schema).fetch_all(&mut conn).await.map_err(|e| e.to_string())?;
    let fks = fk_rows
        .iter()
        .map(|r| ErFk {
            from_table: r.try_get(0).unwrap_or_default(),
            from_col: r.try_get(1).unwrap_or_default(),
            to_table: r.try_get(2).unwrap_or_default(),
            to_col: r.try_get(3).unwrap_or_default(),
        })
        .collect();
    Ok(ErData { tables, fks })
}

fn search_pattern(search: &str) -> String {
    // LIKE 模式：转义 % 和 _，值由驱动绑定
    format!(
        "%{}%",
        search
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

pub(super) async fn fulltext_search(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    tables: Vec<String>,
    search: &str,
    per: i64,
) -> Result<Vec<SearchHit>, String> {
    let pattern = search_pattern(search);
    let mut hits: Vec<SearchHit> = vec![];
    let (mut conn, _t) = pg_connect(config, password).await?;

    let target_tables: Vec<String> = if !tables.is_empty() {
        tables
    } else {
        sqlx::query_scalar::<_, String>(
            "SELECT table_name FROM information_schema.tables \
             WHERE table_schema=$1 AND table_type='BASE TABLE' LIMIT 50",
        )
        .bind(schema)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| e.to_string())?
    };

    for tname in target_tables.iter().take(20) {
        let text_cols: Vec<String> = sqlx::query_scalar::<_, String>(
            "SELECT column_name FROM information_schema.columns \
             WHERE table_schema=$1 AND table_name=$2 \
             AND data_type IN ('character varying','character','text','name') \
             ORDER BY ordinal_position LIMIT 20",
        )
        .bind(schema)
        .bind(tname)
        .fetch_all(&mut conn)
        .await
        .unwrap_or_default();
        if text_cols.is_empty() {
            continue;
        }

        let schema_q = format!(
            "\"{}\".\"{}\"",
            schema.replace('"', "\"\""),
            tname.replace('"', "\"\"")
        );
        let where_parts: Vec<String> = text_cols
            .iter()
            .enumerate()
            .map(|(i, c)| format!("\"{}\" ILIKE ${}", c.replace('"', "\"\""), i + 1))
            .collect();
        let sql = format!(
            "SELECT * FROM {} WHERE {} LIMIT {}",
            schema_q,
            where_parts.join(" OR "),
            per
        );
        let mut q = sqlx::query(&sql);
        for _ in &text_cols {
            q = q.bind(&pattern);
        }
        let rows = q.fetch_all(&mut conn).await.unwrap_or_default();

        for row in rows {
            for (ci, col) in text_cols.iter().enumerate() {
                let val: Option<String> = row.try_get(ci).ok().flatten();
                if let Some(v) = val {
                    if v.to_lowercase().contains(&search.to_lowercase()) {
                        let ncols = row.len();
                        let preview: Vec<String> = (0..5usize.min(ncols))
                            .map(|i| {
                                row.try_get::<Option<String>, _>(i)
                                    .ok()
                                    .flatten()
                                    .unwrap_or_else(|| "NULL".into())
                            })
                            .collect();
                        hits.push(SearchHit {
                            table_name: tname.clone(),
                            column_name: col.clone(),
                            row_preview: preview,
                        });
                        break;
                    }
                }
            }
        }
        if hits.len() > 500 {
            break;
        }
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::search_pattern;

    #[test]
    fn fulltext_search_pattern_preserves_bound_bytes() {
        for (input, expected) in [
            ("普通文本", "%普通文本%"),
            ("%", r"%\%%"),
            ("_", r"%\_%"),
            (r"\", r"%\\%"),
            (r"a\%_b", r"%a\\\%\_b%"),
        ] {
            assert_eq!(search_pattern(input).as_bytes(), expected.as_bytes());
        }
    }
}
