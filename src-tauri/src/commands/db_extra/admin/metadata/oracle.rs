use super::*;

pub(super) async fn data_dictionary(
    config: &ConnConfig,
    password: Option<String>,
    schema: &str,
    only: Option<&HashSet<String>>,
    registry: &DriverRegistry,
) -> Result<Vec<DictTable>, String> {
    let owner = schema.to_uppercase();
    // 懒加载：指定表则直接用，否则列举全部基表
    let names: Vec<String> = if let Some(set) = only {
        set.iter().cloned().collect()
    } else {
        let tr = crate::commands::oracle::execute_query_impl(
            config.clone(),
            format!("SELECT table_name FROM all_tables WHERE owner='{owner}' ORDER BY table_name"),
            password.clone(),
            registry,
        )
        .await?;
        tr.rows
            .iter()
            .filter_map(|r| r.get(0).cloned().flatten())
            .collect()
    };
    let mut out = Vec::new();
    for tname in names {
        if tname.is_empty() {
            continue;
        }
        let tn = tname.replace('\'', "''");
        // 注：all_tab_columns.data_default 是 LONG 类型，用在子查询/函数里会 ORA-00997，
        //     且 OCI 取 LONG 也不可靠 → 默认值置空，仅取 名称/类型/可空/主键/注释。
        let col_sql = format!(
            "SELECT c.column_name, c.data_type, c.nullable, \
               CASE WHEN pk.column_name IS NOT NULL THEN 'PRI' ELSE '' END, \
               '', \
               (SELECT comments FROM all_col_comments cc WHERE cc.owner=c.owner AND cc.table_name=c.table_name AND cc.column_name=c.column_name AND ROWNUM=1) \
             FROM all_tab_columns c \
             LEFT JOIN (SELECT acc.column_name FROM all_constraints ct JOIN all_cons_columns acc ON acc.owner=ct.owner AND acc.constraint_name=ct.constraint_name \
               WHERE ct.constraint_type='P' AND ct.owner='{owner}' AND ct.table_name='{tn}') pk ON pk.column_name=c.column_name \
             WHERE c.owner='{owner}' AND c.table_name='{tn}' ORDER BY c.column_id");
        let cr = crate::commands::oracle::execute_query_impl(
            config.clone(),
            col_sql,
            password.clone(),
            registry,
        )
        .await?;
        let idx_sql = format!(
            "SELECT i.index_name, LISTAGG(ic.column_name, ', ') WITHIN GROUP (ORDER BY ic.column_position), \
               CASE WHEN i.uniqueness='UNIQUE' THEN '1' ELSE '0' END, i.index_type \
             FROM all_indexes i \
             JOIN all_ind_columns ic ON ic.index_owner=i.owner AND ic.index_name=i.index_name \
             WHERE i.table_owner='{owner}' AND i.table_name='{tn}' \
             GROUP BY i.index_name, i.uniqueness, i.index_type ORDER BY i.index_name"
        );
        let ir = crate::commands::oracle::execute_query_impl(
            config.clone(),
            idx_sql,
            password.clone(),
            registry,
        )
        .await
        .unwrap_or_else(|_| empty_query_result());
        let indexes = ir
            .rows
            .into_iter()
            .map(|r| {
                let g = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
                DictIndex {
                    name: g(0),
                    columns: g(1),
                    unique: g(2) == "1",
                    index_type: g(3),
                }
            })
            .collect();
        out.push(DictTable {
            name: tname,
            comment: String::new(),
            columns: dict_cols(cr.rows),
            indexes,
        });
    }
    Ok(out)
}

pub(super) async fn er_data(
    config: &ConnConfig,
    password: Option<String>,
    schema: &str,
    registry: &DriverRegistry,
) -> Result<ErData, String> {
    // Oracle：owner 默认大写；列/主键来自 all_tab_columns + all_constraints(P)
    let owner = schema.to_uppercase();
    let col_sql = format!(
        "SELECT c.table_name, c.column_name, c.data_type, c.nullable, \
           CASE WHEN pk.column_name IS NOT NULL THEN 'PRI' ELSE 'N' END \
         FROM all_tab_columns c \
         LEFT JOIN (SELECT cc.table_name, cc.column_name FROM all_constraints ct \
             JOIN all_cons_columns cc ON cc.owner=ct.owner AND cc.constraint_name=ct.constraint_name \
             WHERE ct.constraint_type='P' AND ct.owner='{owner}') pk \
           ON c.table_name=pk.table_name AND c.column_name=pk.column_name \
         WHERE c.owner='{owner}' ORDER BY c.table_name, c.column_id");
    let cr = crate::commands::oracle::execute_query_impl(
        config.clone(),
        col_sql,
        password.clone(),
        registry,
    )
    .await?;
    let fk_sql = format!(
        "SELECT a.table_name, a.column_name, pk.table_name, pkc.column_name \
         FROM all_constraints c \
         JOIN all_cons_columns a ON a.owner=c.owner AND a.constraint_name=c.constraint_name \
         JOIN all_constraints pk ON pk.owner=c.r_owner AND pk.constraint_name=c.r_constraint_name \
         JOIN all_cons_columns pkc ON pkc.owner=pk.owner AND pkc.constraint_name=pk.constraint_name AND pkc.position=a.position \
         WHERE c.constraint_type='R' AND c.owner='{owner}'");
    let fr = crate::commands::oracle::execute_query_impl(
        config.clone(),
        fk_sql,
        password.clone(),
        registry,
    )
    .await?;
    Ok(ErData {
        tables: build_tables(cr.rows),
        fks: build_fks(fr.rows),
    })
}
