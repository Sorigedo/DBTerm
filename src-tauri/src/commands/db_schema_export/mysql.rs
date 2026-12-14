pub(in crate::commands::db_extra) fn database_ddl(
    raw: &str,
    schema: &str,
) -> Result<String, String> {
    let quoted = quote_identifier(schema);
    let prefix = format!("CREATE DATABASE {quoted}");
    let rest = raw
        .strip_prefix(&prefix)
        .ok_or("数据库原始定义格式异常，已拒绝改写")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return Err("数据库原始定义格式异常".into());
    }
    Ok(format!("CREATE DATABASE IF NOT EXISTS {quoted}{rest}"))
}

pub(in crate::commands::db_extra) fn quote_identifier(value: &str) -> String {
    format!("`{}`", value.replace('`', "``"))
}

pub(in crate::commands::db_extra) fn table_ddl_fragment(
    table: &str,
    ddl: &str,
    records: Option<&str>,
) -> String {
    let table_ref = quote_identifier(table);
    let ddl = ddl.trim_end();
    let terminator = if ddl.ends_with(';') { "" } else { ";" };
    let mut output = format!(
        "-- ----------------------------\n-- Table structure for {table}\n-- ----------------------------\nDROP TABLE IF EXISTS {table_ref};\n{ddl}{terminator}\n\n"
    );
    if let Some(records) = records {
        output.push_str(records);
    }
    output
}

pub(in crate::commands::db_extra) fn view_ddl_fragment(view: &str, ddl: &str) -> String {
    let view_ref = quote_identifier(view);
    let ddl = ddl.trim_end();
    let terminator = if ddl.ends_with(';') { "" } else { ";" };
    format!(
        "-- ----------------------------\n-- View structure for {view}\n-- ----------------------------\nDROP VIEW IF EXISTS {view_ref};\n{ddl}{terminator}\n\n"
    )
}

pub(in crate::commands::db_extra) fn routine_ddl_fragment(
    kind: &str,
    drop_kind: &str,
    name: &str,
    ddl: &str,
) -> String {
    let name_ref = quote_identifier(name);
    format!(
        "-- ----------------------------\n-- {kind} structure for {name}\n-- ----------------------------\nDROP {drop_kind} IF EXISTS {name_ref};\nDELIMITER ;;\n{}\n;;\nDELIMITER ;\n\n",
        ddl.trim_end()
    )
}

#[cfg(test)]
mod tests {
    use super::{database_ddl, routine_ddl_fragment, table_ddl_fragment, view_ddl_fragment};

    #[test]
    fn database_and_table_fragments_are_byte_exact() {
        assert_eq!(
            database_ddl(
                "CREATE DATABASE `sales` DEFAULT CHARACTER SET utf8mb4",
                "sales"
            )
            .unwrap(),
            "CREATE DATABASE IF NOT EXISTS `sales` DEFAULT CHARACTER SET utf8mb4"
        );
        assert_eq!(
            table_ddl_fragment("odd`name", "CREATE TABLE `odd``name` (id int)", None),
            "-- ----------------------------\n-- Table structure for odd`name\n-- ----------------------------\nDROP TABLE IF EXISTS `odd``name`;\nCREATE TABLE `odd``name` (id int);\n\n"
        );
    }

    #[test]
    fn routine_fragment_preserves_delimiter_and_existing_terminator() {
        assert_eq!(
            routine_ddl_fragment("Function", "FUNCTION", "f`x", "CREATE FUNCTION f() RETURNS INT RETURN 1;"),
            "-- ----------------------------\n-- Function structure for f`x\n-- ----------------------------\nDROP FUNCTION IF EXISTS `f``x`;\nDELIMITER ;;\nCREATE FUNCTION f() RETURNS INT RETURN 1;\n;;\nDELIMITER ;\n\n"
        );
    }

    #[test]
    fn view_fragment_preserves_drop_and_ddl_terminator() {
        assert_eq!(
            view_ddl_fragment("active`view", "CREATE VIEW `active``view` AS SELECT 1"),
            "-- ----------------------------\n-- View structure for active`view\n-- ----------------------------\nDROP VIEW IF EXISTS `active``view`;\nCREATE VIEW `active``view` AS SELECT 1;\n\n"
        );
    }

    #[test]
    fn structure_only_is_exactly_the_only_value() {
        assert!(super::structure_only(Some("only")));
        for value in [None, Some("with"), Some("anything")] {
            assert!(!super::structure_only(value));
        }
    }
}

pub(in crate::commands::db_extra) fn structure_only(structure: Option<&str>) -> bool {
    structure == Some("only")
}

pub(in crate::commands::db_extra) async fn export_schema(
    config: crate::models::ConnConfig,
    password: Option<String>,
    schema: String,
    structure: Option<String>,
    path: String,
) -> Result<u64, String> {
    let structure_only = structure_only(structure.as_deref());

    use sqlx::{Executor, Row};
    let (mut conn, _t) = super::super::mysql_connect(&config, password.as_deref()).await?;
    let mysql_header = crate::commands::db_export::mysql_export_session_header(&mut conn).await?;
    let schema = if schema.is_empty() {
        sqlx::query_scalar::<_, Option<String>>("SELECT DATABASE()")
            .fetch_one(&mut conn)
            .await
            .map_err(|e| format!("读取当前数据库失败: {e}"))?
            .filter(|s| !s.is_empty())
            .ok_or("请选择导出数据库")?
    } else {
        schema
    };
    let db_ref = super::super::q_mysql(&schema);
    let database_row = sqlx::query(&format!("SHOW CREATE DATABASE {db_ref}"))
        .fetch_one(&mut conn)
        .await
        .map_err(|e| format!("读取数据库原始定义失败: {e}"))?;
    let database_ddl_raw: String = database_row
        .try_get(1)
        .map_err(|e| format!("读取数据库建库语句失败: {e}"))?;
    let database_ddl = database_ddl(&database_ddl_raw, &schema)?;
    // 切到目标库，便于 SHOW CREATE FUNCTION/PROCEDURE 使用裸名
    conn.execute(sqlx::raw_sql(&super::super::tag_sql(&format!(
        "USE {db_ref}"
    ))))
    .await
    .map_err(|e| format!("切换数据库失败: {e}"))?;

    // 列出基表 / 视图
    let list_base = super::super::tag_sql(&format!(
        "SHOW FULL TABLES FROM {db_ref} WHERE Table_type = 'BASE TABLE'"
    ));
    let tables: Vec<String> = sqlx::query(&list_base)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("列出表失败: {e}"))?
        .iter()
        .filter_map(|r| r.try_get::<String, _>(0).ok())
        .collect();
    let list_view = super::super::tag_sql(&format!(
        "SHOW FULL TABLES FROM {db_ref} WHERE Table_type = 'VIEW'"
    ));
    let views: Vec<String> = sqlx::query(&list_view)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| format!("列出视图失败: {e}"))?
        .iter()
        .filter_map(|r| r.try_get::<String, _>(0).ok())
        .collect();
    // 列出函数 / 存储过程
    let esc = schema.replace('\'', "''");
    let funcs: Vec<String> = sqlx::query(&super::super::tag_sql(&format!(
        "SHOW FUNCTION STATUS WHERE Db = '{esc}'"
    )))
    .fetch_all(&mut conn)
    .await
    .map_err(|e| format!("列出函数失败: {e}"))?
    .iter()
    .filter_map(|r| r.try_get::<String, _>("Name").ok())
    .collect();
    let procs: Vec<String> = sqlx::query(&super::super::tag_sql(&format!(
        "SHOW PROCEDURE STATUS WHERE Db = '{esc}'"
    )))
    .fetch_all(&mut conn)
    .await
    .map_err(|e| format!("列出存储过程失败: {e}"))?
    .iter()
    .filter_map(|r| r.try_get::<String, _>("Name").ok())
    .collect();

    let obj_count = (tables.len() + views.len() + funcs.len() + procs.len()) as u64;
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");

    // 流式写入：避免将整个 dump 拼接为字符串（大库 OOM）
    use std::io::{BufWriter, Write as IoWrite2};
    let mut staged = crate::commands::db_export::StagedExport::new(&path)?;
    let file = std::fs::File::create(&staged.path).map_err(|e| format!("创建文件失败: {e}"))?;
    let mut w = BufWriter::with_capacity(65536, file);

    write!(w, "/*\n DBTerm SQL Dump (整库)\n Schema  : {schema}\n 表 {} · 视图 {} · 函数 {} · 存储过程 {}\n\n Date    : {now}\n*/\n\n",
        tables.len(), views.len(), funcs.len(), procs.len()).map_err(|e| format!("写入失败: {e}"))?;
    write!(w, "{mysql_header}SET NAMES utf8mb4;\nSET FOREIGN_KEY_CHECKS = 0;\n{database_ddl};\nUSE {db_ref};\n\n").map_err(|e| format!("写入失败: {e}"))?;

    for tbl in &tables {
        let tref = super::super::q_mysql(tbl);
        let dr = sqlx::query(&super::super::tag_sql(&format!(
            "SHOW CREATE TABLE {db_ref}.{tref}"
        )))
        .fetch_one(&mut conn)
        .await
        .map_err(|e| format!("获取 {tbl} 建表语句失败: {e}"))?;
        let ddl = dr
            .try_get::<String, _>(1)
            .map_err(|e| format!("读取表 {tbl} 完整定义失败: {e}"))?;
        if ddl.trim().is_empty() {
            return Err(format!("表 {tbl} 定义为空，已中止导出"));
        }
        w.write_all(table_ddl_fragment(tbl, &ddl, None).as_bytes())
            .map_err(|e| format!("写入失败: {e}"))?;

        // 数据：流式，每行写完即释放（不整表装入内存）
        if !structure_only {
            use futures::TryStreamExt;
            write!(w, "-- ----------------------------\n-- Records of {tbl}\n-- ----------------------------\n").map_err(|e| format!("写入失败: {e}"))?;
            let projection = crate::commands::db_export::mysql_export_projection(
                &mut conn,
                &format!("{db_ref}.{tref}"),
            )
            .await?;
            let select_sql =
                super::super::tag_sql(&format!("SELECT {projection} FROM {db_ref}.{tref}"));
            let mut stream = sqlx::query(&select_sql).fetch(&mut conn);
            let mut col_list: Option<String> = None;
            let mut has_rows = false;
            while let Some(row) = stream
                .try_next()
                .await
                .map_err(|e| format!("查询 {tbl} 数据失败: {e}"))?
            {
                if col_list.is_none() {
                    use sqlx::Column;
                    let cols: Vec<String> =
                        row.columns().iter().map(|c| c.name().to_string()).collect();
                    col_list = Some(
                        cols.iter()
                            .map(|c| super::super::q_mysql(c))
                            .collect::<Vec<_>>()
                            .join(", "),
                    );
                    write!(w, "BEGIN;\n").map_err(|e| format!("写入失败: {e}"))?;
                    has_rows = true;
                }
                let vals = crate::commands::db_export::mysql_sql_values(&row)?.join(", ");
                write!(
                    w,
                    "INSERT INTO {tref} ({}) VALUES ({vals});\n",
                    col_list.as_deref().unwrap()
                )
                .map_err(|e| format!("写入失败: {e}"))?;
            }
            if has_rows {
                write!(w, "COMMIT;\n").map_err(|e| format!("写入失败: {e}"))?;
            }
            write!(w, "\n").map_err(|e| format!("写入失败: {e}"))?;
        }
    }

    for v in &views {
        let vref = super::super::q_mysql(v);
        let dr = sqlx::query(&super::super::tag_sql(&format!(
            "SHOW CREATE VIEW {db_ref}.{vref}"
        )))
        .fetch_one(&mut conn)
        .await
        .map_err(|e| format!("获取视图 {v} 失败: {e}"))?;
        let ddl = dr
            .try_get::<String, _>(1)
            .map_err(|e| format!("读取视图 {v} 完整定义失败: {e}"))?;
        if ddl.trim().is_empty() {
            return Err(format!("视图 {v} 定义为空，已中止导出"));
        }
        w.write_all(view_ddl_fragment(v, &ddl).as_bytes())
            .map_err(|e| format!("写入失败: {e}"))?;
    }

    for (kind, names, drop_kw, show_kw, col) in [
        ("Function", &funcs, "FUNCTION", "FUNCTION", 2usize),
        ("Procedure", &procs, "PROCEDURE", "PROCEDURE", 2usize),
    ] {
        for name in names {
            let nref = super::super::q_mysql(name);
            let dr = sqlx::query(&super::super::tag_sql(&format!(
                "SHOW CREATE {show_kw} {nref}"
            )))
            .fetch_one(&mut conn)
            .await
            .map_err(|e| format!("获取{kind} {name} 失败: {e}"))?;
            let ddl = dr
                .try_get::<String, _>(col)
                .map_err(|e| format!("读取 {kind} {name} 完整定义失败: {e}"))?;
            if ddl.trim().is_empty() {
                return Err(format!("{kind} {name} 定义为空或无查看权限，已中止导出"));
            }
            w.write_all(routine_ddl_fragment(kind, drop_kw, name, &ddl).as_bytes())
                .map_err(|e| format!("写入失败: {e}"))?;
        }
    }

    write!(
        w,
        "SET FOREIGN_KEY_CHECKS = 1;\n{}",
        crate::commands::db_export::MYSQL_EXPORT_SESSION_FOOTER
    )
    .map_err(|e| format!("写入失败: {e}"))?;
    w.flush().map_err(|e| format!("刷新文件失败: {e}"))?;
    drop(w);
    staged.commit()?;
    Ok(obj_count)
}
