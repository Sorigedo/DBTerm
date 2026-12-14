use super::*;

pub(super) async fn data_dictionary(
    config: &ConnConfig,
    schema: &str,
    only: Option<&HashSet<String>>,
) -> Result<Vec<DictTable>, String> {
    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions, Row};
    use std::str::FromStr;
    let schema_name = if schema.is_empty() { "main" } else { schema };
    let url = sqlite_url(config)?;
    let opts = SqliteConnectOptions::from_str(&url)
        .map_err(|e| format!("SQLite URL 解析失败: {e}"))?
        .read_only(true)
        .busy_timeout(std::time::Duration::from_secs(10))
        .log_statements(log::LevelFilter::Off);
    let mut conn = opts
        .connect()
        .await
        .map_err(|e| format!("SQLite 连接失败: {e}"))?;

    // 列出所有普通表（type='table'，排除系统表）
    let tbl_rows = sqlx::query(&format!(
        "SELECT name FROM {}.sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        q_dq(schema_name)
    )).fetch_all(&mut conn).await.map_err(|e| format!("{e}"))?;

    let mut tables_out = Vec::new();
    for trow in &tbl_rows {
        let tname: String = trow.try_get(0).unwrap_or_default();
        if let Some(set) = only {
            if !set.contains(&tname) {
                continue;
            }
        }

        // PRAGMA table_info: cid, name, type, notnull, dflt_value, pk
        let pragma_q = format!("PRAGMA {}.table_info({})", q_dq(schema_name), q_dq(&tname));
        let col_rows = sqlx::query(&pragma_q)
            .fetch_all(&mut conn)
            .await
            .unwrap_or_default();
        let columns: Vec<DictColumn> = col_rows
            .iter()
            .map(|r| {
                let notnull: i64 = r.try_get(3).unwrap_or(0);
                let pk: i64 = r.try_get(5).unwrap_or(0);
                DictColumn {
                    name: r.try_get(1).unwrap_or_default(),
                    data_type: r.try_get(2).unwrap_or_default(),
                    nullable: notnull == 0,
                    key_type: if pk > 0 { "PRI".into() } else { String::new() },
                    default_val: r
                        .try_get::<Option<String>, _>(4)
                        .unwrap_or(None)
                        .unwrap_or_default(),
                    extra: String::new(),
                    comment: String::new(),
                }
            })
            .collect();

        // PRAGMA index_list: seq, name, unique, origin, partial
        let idxlist_q = format!("PRAGMA {}.index_list({})", q_dq(schema_name), q_dq(&tname));
        let idx_list_rows = sqlx::query(&idxlist_q)
            .fetch_all(&mut conn)
            .await
            .unwrap_or_default();
        let mut indexes: Vec<DictIndex> = Vec::new();
        for irow in &idx_list_rows {
            let iname: String = irow.try_get(1).unwrap_or_default();
            let unique: i64 = irow.try_get(2).unwrap_or(0);
            // PRAGMA index_info: seqno, cid, name
            let iinfo_q = format!("PRAGMA {}.index_info({})", q_dq(schema_name), q_dq(&iname));
            let iinfo_rows = sqlx::query(&iinfo_q)
                .fetch_all(&mut conn)
                .await
                .unwrap_or_default();
            let col_names: Vec<String> = iinfo_rows
                .iter()
                .filter_map(|r| r.try_get::<String, _>(2).ok())
                .collect();
            indexes.push(DictIndex {
                name: iname,
                columns: col_names.join(", "),
                unique: unique != 0,
                index_type: "BTREE".into(),
            });
        }

        tables_out.push(DictTable {
            name: tname,
            comment: String::new(),
            columns,
            indexes,
        });
    }
    Ok(tables_out)
}

pub(super) async fn er_data(config: &ConnConfig) -> Result<ErData, String> {
    // SQLite：sqlite_master 取表名，逐表 PRAGMA table_info / foreign_key_list
    let dq = |sql: String| {
        let config = config.clone();
        async move { crate::commands::query::dispatch_query(&config, None, &sql, None).await }
    };
    let tbl_rows = dq("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name".into()).await?;
    let mut tables: Vec<ErTable> = Vec::new();
    let mut fks: Vec<ErFk> = Vec::new();
    for tr in tbl_rows.rows {
        let tname = tr.get(0).cloned().flatten().unwrap_or_default();
        if tname.is_empty() {
            continue;
        }
        let q = format!("\"{}\"", tname.replace('"', "\"\""));
        // 列：cid,name,type,notnull,dflt,pk
        let ci = dq(format!("PRAGMA table_info({q})")).await?;
        let columns = ci
            .rows
            .iter()
            .map(|r| {
                let g = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
                ErColumn {
                    name: g(1),
                    data_type: g(2),
                    is_pk: g(5) != "0" && !g(5).is_empty(),
                    is_nullable: g(3) == "0",
                }
            })
            .collect();
        tables.push(ErTable {
            name: tname.clone(),
            columns,
        });
        // 外键：id,seq,table,from,to,...
        let fl = dq(format!("PRAGMA foreign_key_list({q})")).await?;
        for r in &fl.rows {
            let g = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
            fks.push(ErFk {
                from_table: tname.clone(),
                from_col: g(3),
                to_table: g(2),
                to_col: g(4),
            });
        }
    }
    Ok(ErData { tables, fks })
}
