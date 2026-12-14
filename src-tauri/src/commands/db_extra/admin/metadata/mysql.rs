use super::*;
use sqlx::Row;

pub(super) async fn data_dictionary(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    only: Option<&HashSet<String>>,
) -> Result<Vec<DictTable>, String> {
    let (mut conn, _t) = mysql_connect(config, password).await?;
    let schema_name = if schema.is_empty() {
        config.database.as_deref().unwrap_or("")
    } else {
        schema
    };

    // Get tables with comments
    let tbl_sql = format!(
        "SELECT TABLE_NAME, TABLE_COMMENT FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = '{}' AND TABLE_TYPE = 'BASE TABLE' ORDER BY TABLE_NAME",
        schema_name.replace('\'', "\\'")
    );
    let tbl_rows = sqlx::query(&tbl_sql)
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
        let tcomment: String = trow.try_get(1).unwrap_or_default();

        // Columns
        // CAST AS CHAR：information_schema 的 mediumtext/text 列在 sqlx 里会按二进制解码，
        // 不 CAST 则 try_get::<String> 失败 → 取空串（类型/键/注释全空）。
        let col_sql = format!(
            "SELECT CAST(COLUMN_NAME AS CHAR), CAST(COLUMN_TYPE AS CHAR), CAST(IS_NULLABLE AS CHAR), \
                    CAST(COLUMN_KEY AS CHAR), CAST(COLUMN_DEFAULT AS CHAR), CAST(EXTRA AS CHAR), CAST(COLUMN_COMMENT AS CHAR) \
             FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = '{}' AND TABLE_NAME = '{}' ORDER BY ORDINAL_POSITION",
            schema_name.replace('\'', "\\'"), tname.replace('\'', "\\'")
        );
        let col_rows = sqlx::query(&col_sql)
            .fetch_all(&mut conn)
            .await
            .unwrap_or_default();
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
                key_type: r.try_get(3).unwrap_or_default(),
                default_val: r
                    .try_get::<Option<String>, _>(4)
                    .unwrap_or(None)
                    .unwrap_or_default(),
                extra: r.try_get(5).unwrap_or_default(),
                comment: r.try_get(6).unwrap_or_default(),
            })
            .collect();

        // Indexes
        let idx_sql = format!(
            "SELECT CAST(INDEX_NAME AS CHAR), \
                    CASE WHEN COUNT(*) = COUNT(COLUMN_NAME) AND COUNT(SUB_PART) = 0 \
                         THEN CAST(GROUP_CONCAT(COLUMN_NAME ORDER BY SEQ_IN_INDEX) AS CHAR) \
                         ELSE '' END, \
                    CAST(NON_UNIQUE = 0 AS SIGNED), CAST(INDEX_TYPE AS CHAR) \
             FROM information_schema.STATISTICS \
             WHERE TABLE_SCHEMA = '{}' AND TABLE_NAME = '{}' \
             GROUP BY INDEX_NAME, NON_UNIQUE, INDEX_TYPE ORDER BY INDEX_NAME",
            schema_name.replace('\'', "\\'"),
            tname.replace('\'', "\\'")
        );
        let idx_rows = sqlx::query(&idx_sql)
            .fetch_all(&mut conn)
            .await
            .unwrap_or_default();
        let indexes = idx_rows
            .iter()
            .map(|r| DictIndex {
                name: r.try_get(0).unwrap_or_default(),
                columns: r.try_get(1).unwrap_or_default(),
                unique: r.try_get::<i32, _>(2).unwrap_or(0) != 0,
                index_type: r.try_get(3).unwrap_or_default(),
            })
            .collect();

        tables.push(DictTable {
            name: tname,
            comment: tcomment,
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
    let (mut conn, _t) = mysql_connect(config, password).await?;
    let rows = sqlx::query(
        "SHOW GLOBAL STATUS WHERE Variable_name IN \
         ('Queries','Threads_connected','Threads_running','Uptime',\
         'Innodb_buffer_pool_reads','Innodb_buffer_pool_read_requests')",
    )
    .fetch_all(&mut conn)
    .await
    .map_err(|e| e.to_string())?;
    let mut m = std::collections::HashMap::<String, u64>::new();
    for r in &rows {
        let k: String = r.try_get(0).unwrap_or_default();
        let v: String = r.try_get(1).unwrap_or_default();
        m.insert(k, v.parse().unwrap_or(0));
    }
    let reads = *m.get("Innodb_buffer_pool_reads").unwrap_or(&0) as f64;
    let reqs = *m.get("Innodb_buffer_pool_read_requests").unwrap_or(&1) as f64;
    let hit = if reqs > 0.0 { 1.0 - reads / reqs } else { -1.0 };
    Ok(InstanceMetrics {
        queries: *m.get("Queries").unwrap_or(&0),
        connections: *m.get("Threads_connected").unwrap_or(&0),
        threads_running: *m.get("Threads_running").unwrap_or(&0),
        uptime_s: *m.get("Uptime").unwrap_or(&0),
        buf_pool_hit: hit,
        db_type: "mysql".into(),
    })
}

pub(super) async fn er_data(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<ErData, String> {
    let (mut conn, _t) = mysql_connect(config, password).await?;
    let col_rows = sqlx::query(
        "SELECT TABLE_NAME, COLUMN_NAME, DATA_TYPE, IS_NULLABLE, COLUMN_KEY \
         FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? \
         ORDER BY TABLE_NAME, ORDINAL_POSITION",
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
        "SELECT TABLE_NAME, COLUMN_NAME, REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME \
         FROM information_schema.KEY_COLUMN_USAGE \
         WHERE TABLE_SCHEMA=? AND REFERENCED_TABLE_NAME IS NOT NULL",
    )
    .bind(schema)
    .fetch_all(&mut conn)
    .await
    .map_err(|e| e.to_string())?;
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
    let (mut conn, _t) = mysql_connect(config, password).await?;

    let target_tables: Vec<String> = if !tables.is_empty() {
        tables
    } else {
        sqlx::query_scalar::<_, String>(
            "SELECT TABLE_NAME FROM information_schema.TABLES \
             WHERE TABLE_SCHEMA=? AND TABLE_TYPE='BASE TABLE' LIMIT 50",
        )
        .bind(schema)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| e.to_string())?
    };

    for tname in target_tables.iter().take(20) {
        let text_cols: Vec<String> = sqlx::query_scalar::<_, String>(
            "SELECT COLUMN_NAME FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA=? AND TABLE_NAME=? \
             AND DATA_TYPE IN ('varchar','char','text','tinytext','mediumtext','longtext','enum','set') \
             ORDER BY ORDINAL_POSITION LIMIT 20")
            .bind(schema).bind(tname).fetch_all(&mut conn).await.unwrap_or_default();
        if text_cols.is_empty() {
            continue;
        }

        let schema_q = format!(
            "`{}`.`{}`",
            schema.replace('`', "``"),
            tname.replace('`', "``")
        );
        let where_parts: Vec<String> = text_cols
            .iter()
            .map(|c| format!("`{}` LIKE ? ESCAPE '\\\\'", c.replace('`', "``")))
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
