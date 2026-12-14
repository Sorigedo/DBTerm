use super::*;

pub(super) async fn data_dictionary(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    only: Option<&HashSet<String>>,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<Vec<DictTable>, String> {
    // DuckDB schema 参数使用 catalog<US>schema；旧调用仍按 catalog.main 解释。
    let (catalog_name, schema_name) = schema
        .split_once('\u{1f}')
        .map(|(c, s)| (c, s))
        .unwrap_or((if schema.is_empty() { "memory" } else { schema }, "main"));
    let sql = format!(
        "SELECT table_name, column_name, data_type, is_nullable, column_default \
         FROM information_schema.columns WHERE table_catalog = '{}' AND table_schema = '{}' \
         ORDER BY table_name, ordinal_position",
        catalog_name.replace('\'', "''"),
        schema_name.replace('\'', "''")
    );
    let result = dispatch_duck_query(id, config, &sql, duck_pool, registry).await?;

    // 按 table_name 分组
    let mut map: std::collections::BTreeMap<String, Vec<DictColumn>> =
        std::collections::BTreeMap::new();
    for row in result.rows {
        let g = |i: usize| row.get(i).and_then(|v| v.clone()).unwrap_or_default();
        let tbl = g(0);
        if let Some(set) = only {
            if !set.contains(&tbl) {
                continue;
            }
        }
        let col = DictColumn {
            name: g(1),
            data_type: g(2),
            nullable: g(3).to_uppercase() == "YES",
            key_type: String::new(),
            default_val: row.get(4).and_then(|v| v.clone()).unwrap_or_default(),
            extra: String::new(),
            comment: String::new(),
        };
        map.entry(tbl).or_default().push(col);
    }
    let idx_sql = format!(
        "SELECT table_name, index_name, is_unique, sql FROM duckdb_indexes() \
         WHERE database_name = '{}' AND schema_name = '{}' ORDER BY table_name, index_name",
        catalog_name.replace('\'', "''"),
        schema_name.replace('\'', "''")
    );
    let idx_result = dispatch_duck_query(id, config, &idx_sql, duck_pool, registry)
        .await
        .unwrap_or_else(|_| empty_query_result());
    let mut idx_map: std::collections::BTreeMap<String, Vec<DictIndex>> =
        std::collections::BTreeMap::new();
    for row in idx_result.rows {
        let g = |i: usize| row.get(i).and_then(|v| v.clone()).unwrap_or_default();
        let tbl = g(0);
        if let Some(set) = only {
            if !set.contains(&tbl) {
                continue;
            }
        }
        let sql_def = g(3);
        idx_map.entry(tbl).or_default().push(DictIndex {
            name: g(1),
            columns: dict_index_columns_from_sql(&sql_def),
            unique: g(2).eq_ignore_ascii_case("true") || g(2) == "1",
            index_type: "BTREE".into(),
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
    id: &str,
    config: &ConnConfig,
    schema: &str,
    duck_pool: &DuckPool,
    registry: &DriverRegistry,
) -> Result<ErData, String> {
    // DuckDB 走 information_schema；外键约束元数据有限，仅取列（关系靠前端命名推断）
    let col_sql = format!(
        "SELECT table_name, column_name, data_type, is_nullable, '' \
         FROM information_schema.columns WHERE table_schema='{}' \
         ORDER BY table_name, ordinal_position",
        schema.replace('\'', "''")
    );
    let cr = dispatch_duck_query(id, config, &col_sql, duck_pool, registry).await?;
    Ok(ErData {
        tables: build_tables(cr.rows),
        fks: vec![],
    })
}

fn dict_index_columns_from_sql(sql: &str) -> String {
    let Some(start) = sql.rfind('(') else {
        return String::new();
    };
    let Some(end) = sql.rfind(')') else {
        return String::new();
    };
    if end <= start {
        return String::new();
    }
    sql[start + 1..end]
        .split(',')
        .map(|s| {
            let mut v = s.trim().trim_matches('"').trim_matches('`').to_string();
            if v.starts_with('[') && v.ends_with(']') && v.len() > 1 {
                v = v[1..v.len() - 1].to_string();
            }
            let upper = v.to_ascii_uppercase();
            for suffix in [" ASC", " DESC"] {
                if upper.ends_with(suffix) {
                    v.truncate(v.len().saturating_sub(suffix.len()));
                    break;
                }
            }
            v.trim().to_string()
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}
