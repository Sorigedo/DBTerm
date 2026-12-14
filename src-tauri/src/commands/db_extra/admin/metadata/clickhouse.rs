use super::*;

pub(super) async fn data_dictionary(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    only: Option<&HashSet<String>>,
) -> Result<Vec<DictTable>, String> {
    let sc = schema.replace('\'', "''");
    let cr = crate::commands::query::dispatch_query(
        config,
        password,
        &format!(
            "SELECT table, name, type, if(startsWith(type,'Nullable'),'YES',''), \
            if(is_in_primary_key=1,'PRI',''), default_expression, comment \
          FROM system.columns WHERE database='{sc}' ORDER BY table, position"
        ),
        None,
    )
    .await?;
    let mut map: std::collections::BTreeMap<String, Vec<DictColumn>> =
        std::collections::BTreeMap::new();
    for r in cr.rows {
        let g = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
        let tname = g(0);
        if let Some(set) = only {
            if !set.contains(&tname) {
                continue;
            }
        }
        let n = g(3);
        map.entry(tname).or_default().push(DictColumn {
            name: g(1),
            data_type: g(2),
            nullable: n == "YES",
            key_type: g(4),
            default_val: g(5),
            extra: String::new(),
            comment: g(6),
        });
    }
    let ir = crate::commands::query::dispatch_query(config, password,
        &format!("SELECT table, name, expr, type FROM system.data_skipping_indices WHERE database='{sc}' ORDER BY table, name"), None)
        .await
        .unwrap_or_else(|_| empty_query_result());
    let mut idx_map: std::collections::BTreeMap<String, Vec<DictIndex>> =
        std::collections::BTreeMap::new();
    for r in ir.rows {
        let g = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
        let tname = g(0);
        if let Some(set) = only {
            if !set.contains(&tname) {
                continue;
            }
        }
        idx_map.entry(tname).or_default().push(DictIndex {
            name: g(1),
            columns: g(2),
            unique: false,
            index_type: g(3),
        });
    }
    Ok(map
        .into_iter()
        .map(|(name, columns)| {
            let indexes = idx_map.remove(&name).unwrap_or_default();
            DictTable {
                name,
                comment: String::new(),
                columns,
                indexes,
            }
        })
        .collect())
}

pub(super) async fn er_data(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<ErData, String> {
    // ClickHouse 无外键概念；列来自 system.columns，主键用 is_in_primary_key
    let col_sql = format!(
        "SELECT table, name, type, if(startsWith(type,'Nullable'),'YES',''), \
           if(is_in_primary_key=1,'PRI','') \
         FROM system.columns WHERE database='{}' ORDER BY table, position",
        schema.replace('\'', "''")
    );
    let cr = crate::commands::query::dispatch_query(config, password, &col_sql, None).await?;
    Ok(ErData {
        tables: build_tables(cr.rows),
        fks: vec![],
    })
}
