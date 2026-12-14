use super::*;

pub(super) async fn data_dictionary(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    only: Option<&HashSet<String>>,
    ss_schema: Option<&str>,
    ss_pool: &SsPool,
) -> Result<Vec<DictTable>, String> {
    // SQL Server 的「schema」实为数据库名：用三段式名 [库].INFORMATION_SCHEMA.xxx 跨库查
    let db = schema.replace(']', "]]");
    let names: Vec<String> = if let Some(set) = only {
        set.iter().cloned().collect()
    } else {
        let tr = dispatch_ss_query(id, config,
            &format!("SELECT TABLE_NAME FROM [{db}].INFORMATION_SCHEMA.TABLES WHERE TABLE_TYPE='BASE TABLE' ORDER BY TABLE_NAME"),
            ss_pool).await?;
        tr.rows
            .iter()
            .filter_map(|r| r.get(0).cloned().flatten())
            .collect()
    };
    let selected = ss_schema.map(|value| value.replace(char::from(39), "''"));
    let mut out = Vec::new();
    for tname in names {
        if tname.is_empty() {
            continue;
        }
        let tn = tname.replace('\'', "''");
        let target_sql = format!("SELECT s.name FROM [{db}].sys.tables t JOIN [{db}].sys.schemas s ON s.schema_id=t.schema_id WHERE t.name=N'{tn}'{}", selected.as_ref().map(|value| format!(" AND s.name=N'{value}'")).unwrap_or_default());
        let candidates = dispatch_ss_query(id, config, &target_sql, ss_pool).await?;
        if candidates.rows.len() != 1 {
            return Err(format!("数据字典目标 {tname} 无法唯一定位，请指定 schema"));
        }
        let actual_schema = candidates.rows[0]
            .first()
            .and_then(|v| v.as_deref())
            .ok_or("无法读取数据字典目标schema")?
            .replace(char::from(39), "''");
        let col_sql = format!(
            "SELECT c.COLUMN_NAME, c.DATA_TYPE, c.IS_NULLABLE, \
               CASE WHEN pk.COLUMN_NAME IS NOT NULL THEN 'PRI' ELSE '' END, \
               ISNULL(c.COLUMN_DEFAULT,''), '' \
             FROM [{db}].INFORMATION_SCHEMA.COLUMNS c \
             LEFT JOIN (SELECT ku.COLUMN_NAME FROM [{db}].INFORMATION_SCHEMA.TABLE_CONSTRAINTS tc \
                 JOIN [{db}].INFORMATION_SCHEMA.KEY_COLUMN_USAGE ku ON tc.CONSTRAINT_CATALOG=ku.CONSTRAINT_CATALOG AND tc.CONSTRAINT_SCHEMA=ku.CONSTRAINT_SCHEMA AND tc.CONSTRAINT_NAME=ku.CONSTRAINT_NAME AND tc.TABLE_CATALOG=ku.TABLE_CATALOG AND tc.TABLE_SCHEMA=ku.TABLE_SCHEMA AND tc.TABLE_NAME=ku.TABLE_NAME \
                 WHERE tc.CONSTRAINT_TYPE='PRIMARY KEY' AND tc.TABLE_NAME=N'{tn}' AND tc.TABLE_SCHEMA=N'{actual_schema}') pk ON pk.COLUMN_NAME=c.COLUMN_NAME \
             WHERE c.TABLE_NAME=N'{tn}' AND c.TABLE_SCHEMA=N'{actual_schema}' ORDER BY c.ORDINAL_POSITION",
            db = db, tn = tn);
        let cr = dispatch_ss_query(id, config, &col_sql, ss_pool).await?;
        let idx_sql = format!(
            "SELECT i.name, \
               STUFF((SELECT ', ' + c2.name \
                      FROM [{db}].sys.index_columns ic2 \
                      JOIN [{db}].sys.columns c2 ON c2.object_id=ic2.object_id AND c2.column_id=ic2.column_id \
                      WHERE ic2.object_id=i.object_id AND ic2.index_id=i.index_id AND ic2.key_ordinal>0 \
                      ORDER BY ic2.key_ordinal FOR XML PATH(''), TYPE).value('.', 'NVARCHAR(MAX)'), 1, 2, ''), \
               CASE WHEN i.is_unique=1 THEN '1' ELSE '0' END, i.type_desc \
             FROM [{db}].sys.indexes i \
             JOIN [{db}].sys.tables t ON t.object_id=i.object_id \
             JOIN [{db}].sys.schemas s ON s.schema_id=t.schema_id \
             WHERE t.name=N'{tn}' AND s.name=N'{actual_schema}' AND i.index_id>0 AND i.is_hypothetical=0 \
             ORDER BY i.name",
            db = db, tn = tn);
        let ir = dispatch_ss_query(id, config, &idx_sql, ss_pool)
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
    id: &str,
    config: &ConnConfig,
    schema: &str,
    ss_pool: &SsPool,
) -> Result<ErData, String> {
    // SQL Server 的「schema」实为数据库名。用三段式名 [库].INFORMATION_SCHEMA.xxx 直接跨库查
    // （不能用 USE [库];SELECT 多语句——dispatch_ss_query 只取第一个结果集，会拿到 USE 的空集）。
    let db = schema.replace(']', "]]");
    let col_sql = format!(
        "SELECT c.TABLE_NAME, c.COLUMN_NAME, c.DATA_TYPE, c.IS_NULLABLE, \
           CASE WHEN pk.COLUMN_NAME IS NOT NULL THEN 'PRI' ELSE '' END \
         FROM [{db}].INFORMATION_SCHEMA.COLUMNS c \
         LEFT JOIN (SELECT ku.TABLE_NAME, ku.COLUMN_NAME FROM [{db}].INFORMATION_SCHEMA.TABLE_CONSTRAINTS tc \
             JOIN [{db}].INFORMATION_SCHEMA.KEY_COLUMN_USAGE ku ON tc.CONSTRAINT_NAME=ku.CONSTRAINT_NAME AND tc.TABLE_SCHEMA=ku.TABLE_SCHEMA \
             WHERE tc.CONSTRAINT_TYPE='PRIMARY KEY') pk \
           ON c.TABLE_NAME=pk.TABLE_NAME AND c.COLUMN_NAME=pk.COLUMN_NAME \
         ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION");
    let cr = dispatch_ss_query(id, config, &col_sql, ss_pool).await?;
    let fk_sql = format!(
        "SELECT fk.TABLE_NAME, cu.COLUMN_NAME, pk.TABLE_NAME, pt.COLUMN_NAME \
         FROM [{db}].INFORMATION_SCHEMA.REFERENTIAL_CONSTRAINTS rc \
         JOIN [{db}].INFORMATION_SCHEMA.TABLE_CONSTRAINTS fk ON fk.CONSTRAINT_NAME=rc.CONSTRAINT_NAME \
         JOIN [{db}].INFORMATION_SCHEMA.TABLE_CONSTRAINTS pk ON pk.CONSTRAINT_NAME=rc.UNIQUE_CONSTRAINT_NAME \
         JOIN [{db}].INFORMATION_SCHEMA.KEY_COLUMN_USAGE cu ON cu.CONSTRAINT_NAME=rc.CONSTRAINT_NAME \
         JOIN [{db}].INFORMATION_SCHEMA.KEY_COLUMN_USAGE pt ON pt.CONSTRAINT_NAME=rc.UNIQUE_CONSTRAINT_NAME AND pt.ORDINAL_POSITION=cu.ORDINAL_POSITION");
    let fr = dispatch_ss_query(id, config, &fk_sql, ss_pool).await?;
    Ok(ErData {
        tables: build_tables(cr.rows),
        fks: build_fks(fr.rows),
    })
}
