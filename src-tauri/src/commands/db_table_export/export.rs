use super::super::*;
use super::*;
use tauri::Emitter;

#[cfg(test)]
mod tests {
    use super::final_columns;

    #[test]
    fn empty_query_uses_strategy_columns_and_rows_keep_observed_columns() {
        assert_eq!(
            final_columns(Vec::new(), vec!["id".into(), "name".into()]),
            vec!["id", "name"]
        );
        assert_eq!(
            final_columns(vec!["observed".into()], vec!["metadata".into()]),
            vec!["observed"]
        );
    }
}

fn final_columns(observed: Vec<String>, from_strategy: Vec<String>) -> Vec<String> {
    if observed.is_empty() {
        from_strategy
    } else {
        observed
    }
}

pub(crate) async fn db_export_table_impl(
    id: String,
    schema: String,
    table: String,
    format: String,
    where_clause: Option<String>,
    path: String,
    // 结构导出（仅 format="sql" 生效）："only"=仅结构 / "with"=结构+数据 / None=仅数据
    structure: Option<String>,
    task_id: Option<String>,
    cancel_map: State<'_, super::super::super::db_export::ExportCancelMap>,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, super::super::super::duckdb::DuckPool>,
    ss_pool: State<'_, super::super::super::sqlserver::SsPool>,
    registry: State<'_, super::super::super::driver::DriverRegistry>,
    app_handle: tauri::AppHandle,
) -> Result<u64, String> {
    validate_ident(&table)?;
    if !schema.is_empty() {
        validate_ident(&schema)?;
    }
    if let Some(ref w) = where_clause {
        validate_where(w)?;
    }
    validate_path(&path)?;

    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    struct ExportCleanup {
        map: super::super::super::db_export::ExportCancelMap,
        task_id: Option<String>,
        flag: Arc<AtomicBool>,
        path: Option<String>,
        completed: bool,
    }
    impl Drop for ExportCleanup {
        fn drop(&mut self) {
            if let Some(id) = &self.task_id {
                let mut map = self
                    .map
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if map
                    .get(id)
                    .is_some_and(|flag| Arc::ptr_eq(flag, &self.flag))
                {
                    map.remove(id);
                }
            }
            if !self.completed {
                if let Some(path) = &self.path {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }
    let cancel = Arc::new(AtomicBool::new(false));
    if let Some(id) = &task_id {
        let mut map = cancel_map.lock().map_err(|_| "导出取消状态不可用")?;
        if map.contains_key(id) {
            return Err("导出任务 ID 已在使用中".into());
        }
        map.insert(id.clone(), Arc::clone(&cancel));
    }
    let mut cleanup = ExportCleanup {
        map: Arc::clone(&cancel_map),
        task_id: task_id.clone(),
        flag: Arc::clone(&cancel),
        path: None,
        completed: false,
    };
    let (config, password) = load_conn(&id, &storage).await?;
    let export_started = Instant::now();
    let progress_event = task_id.as_ref().map(|tid| format!("export_progress_{tid}"));
    let emit_progress = |rows: u64, done: bool, file_bytes: u64| {
        if let Some(ref event) = progress_event {
            let elapsed_ms = export_started.elapsed().as_millis() as u64;
            let _ = app_handle.emit(
                event,
                crate::commands::db_export::ExportProgressEvt {
                    rows,
                    elapsed_ms,
                    rows_per_sec: if elapsed_ms > 0 {
                        rows * 1000 / elapsed_ms
                    } else {
                        0
                    },
                    file_bytes,
                    done,
                    cancelled: false,
                    error: None,
                    phase: None,
                },
            );
        }
    };
    emit_progress(0, false, 0);
    // 提前留存连接类型：Oracle 分支会 move config，后续写文件头/行/尾仍需按方言判断
    let conn_type = config.conn_type.clone();
    let strategy = ExportStrategy::for_format(&conn_type, &format);
    if strategy == ExportStrategy::Unsupported {
        return Err("此连接类型暂不支持导出操作".into());
    }

    let (_, _, where_prefix) = strategies::build_table_reference(strategy, &schema, &table);

    let select_sql = match &where_clause {
        Some(w) if !w.trim().is_empty() => format!("SELECT * FROM {where_prefix} WHERE {w}"),
        _ => format!("SELECT * FROM {where_prefix}"),
    };
    let tagged_sql = tag_sql(&select_sql);

    // XLSX has a dedicated streaming writer with native-type serializers.
    // Keep large exports out of this command's legacy Vec-backed path.
    if format == "xlsx" {
        cleanup.completed = true;
        drop(cleanup);
        return super::super::super::db_export::db_stream_export(
            id,
            select_sql,
            path,
            format,
            "utf8".into(),
            table,
            task_id.unwrap_or_else(|| format!("table-export-{}", uuid::Uuid::new_v4())),
            None,
            None,
            storage,
            ss_pool,
            duck_pool,
            registry,
            cancel_map,
            app_handle,
        )
        .await;
    }

    // SQL rows must retain native types. The stream exporter owns the strict
    // serializers; display-only CSV/JSON conversions remain below.
    if format == "sql" && strategy != ExportStrategy::Mysql {
        if structure.is_some() {
            return Err("结构导出目前仅支持 MySQL 系数据库".into());
        }
        let names = strategies::discover_columns(
            strategy,
            &id,
            &config,
            password.as_deref(),
            &schema,
            &table,
            &*ss_pool,
        )
        .await?;
        if names.is_empty() {
            return Err("未找到可导出的非生成列".into());
        }
        let projection = names
            .iter()
            .map(|name| strategies::quote_identifier(strategy, name))
            .collect::<Vec<_>>()
            .join(", ");
        let filter = where_clause
            .as_deref()
            .filter(|w| !w.trim().is_empty())
            .map(|w| format!(" WHERE {w}"))
            .unwrap_or_default();
        let select_sql = format!("SELECT {projection} FROM {where_prefix}{filter}");
        cleanup.completed = true;
        drop(cleanup);
        return super::super::super::db_export::db_stream_export(
            id,
            select_sql,
            path,
            format,
            "utf8".into(),
            table,
            task_id.unwrap_or_else(|| format!("table-export-{}", uuid::Uuid::new_v4())),
            None,
            None,
            storage,
            ss_pool,
            duck_pool,
            registry,
            cancel_map,
            app_handle,
        )
        .await;
    }

    // 结构导出仅支持 MySQL 系（SHOW CREATE TABLE）
    if structure.is_some() && strategy != ExportStrategy::Mysql {
        return Err("结构导出目前仅支持 MySQL 系数据库".into());
    }
    let structure_only = structure.as_deref() == Some("only");
    // SQL archive context and raw DDL must come from the exact row session.
    let mut mysql_export_session = if strategy == ExportStrategy::Mysql {
        Some(strategies::open_mysql_export_session(&config, password.as_deref()).await?)
    } else {
        None
    };
    if format == "sql" {
        if let Some((conn, _t)) = mysql_export_session.as_mut() {
            strategies::prepare_mysql_sql_export(
                &mut *conn,
                &schema,
                &table,
                &where_prefix,
                structure_only,
            )
            .await?;
        }
    }
    // 在创建输出文件前读取源定义：读取失败必须终止，不能输出缺少结构的“成功”文件。
    let ddl_str: Option<String> = if format == "sql" && structure.is_some() {
        let (conn, _t) = mysql_export_session
            .as_mut()
            .ok_or("MySQL 导出会话不存在")?;
        Some(strategies::mysql_read_create_table(&mut *conn, &where_prefix).await?)
    } else {
        None
    };

    let mysql_session_header = if format == "sql" && strategy == ExportStrategy::Mysql {
        let (conn, _t) = mysql_export_session
            .as_mut()
            .ok_or("MySQL 导出会话不存在")?;
        Some(strategies::mysql_session_header(&mut *conn).await?)
    } else {
        None
    };

    // 辅助：XML/Excel 转义
    fn xml_esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    }
    fn xml_esc_val(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }
    fn is_plain_number(s: &str) -> bool {
        if s.is_empty() {
            return false;
        }
        let body = s.strip_prefix('-').unwrap_or(s);
        if body.len() > 1 && body.starts_with('0') && !body.starts_with("0.") {
            return false;
        }
        s.parse::<f64>().is_ok() && !s.contains(['e', 'E', 'x', 'X'])
    }
    fn xml_tag(s: &str) -> String {
        let t: String = s
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        match t.chars().next() {
            Some(c) if c.is_ascii_alphabetic() || c == '_' => t,
            _ => format!("_{t}"),
        }
    }
    fn html_esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    // 流式写入：避免大表全量加载到内存
    // 1. 建立文件写入器
    let mut staged = super::super::super::db_export::StagedExport::new(&path)?;
    let file = std::fs::File::create(&staged.path).map_err(|e| format!("创建文件失败: {e}"))?;
    cleanup.path = Some(staged.path.clone());
    let mut w = std::io::BufWriter::new(file);
    use std::io::Write as IoWrite;

    // 2. 写文件头（格式相关）
    match format.as_str() {
        "sql" => {
            let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            let schema_disp = if schema.is_empty() {
                "-"
            } else {
                schema.as_str()
            };
            write!(w, "/*\n DBTerm SQL Dump\n Schema  : {schema_disp}\n Table   : {table}\n\n Date    : {now}\n*/\n\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
            // SET NAMES / FOREIGN_KEY_CHECKS 为 MySQL 专有，其它方言不输出，避免导回报错
            if strategy == ExportStrategy::Mysql {
                write!(
                    w,
                    "{}",
                    strategies::mysql_sql_header(mysql_session_header.as_deref().unwrap_or(""))
                )
                .map_err(|e| format!("写入失败: {e}"))?;
            }
            if let Some(ref d) = ddl_str {
                write!(w, "{}", strategies::mysql_table_ddl_section(&table, d))
                    .map_err(|e| format!("写入导出文件失败: {e}"))?;
            }
        }
        "html" => {
            let t_name = html_esc(&table);
            write!(w, "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>{t_name}</title>\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
            write!(w, "<style>table{{border-collapse:collapse;font-family:-apple-system,Segoe UI,sans-serif;font-size:13px}}\
                       th,td{{border:1px solid #ccc;padding:6px 10px;text-align:left;white-space:nowrap}}\
                       th{{background:#f2f2f2;font-weight:600}}tr:nth-child(even) td{{background:#fafafa}}</style>\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
            write!(w, "</head>\n<body>\n<table>\n<thead>\n<tr>")
                .map_err(|e| format!("写入导出文件失败: {e}"))?;
        }
        "excel" | "xls" | "xlsx" => {
            write!(
                w,
                "<?xml version=\"1.0\"?>\n<?mso-application progid=\"Excel.Sheet\"?>\n\
                       <Workbook xmlns=\"urn:schemas-microsoft-com:office:spreadsheet\" \
                       xmlns:ss=\"urn:schemas-microsoft-com:office:spreadsheet\">\n\
                       <Worksheet ss:Name=\"Sheet1\">\n<Table>\n"
            )
            .map_err(|e| format!("写入导出文件失败: {e}"))?;
        }
        "xml" => {
            let root = xml_tag(&table);
            write!(w, "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<{root}>\n")
                .map_err(|e| format!("写入导出文件失败: {e}"))?;
        }
        "json" => {
            write!(w, "[\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
        }
        _ => {} // csv / tsv / txt / markdown：列头在知道列名后写
    }

    // 3. 流式读取并写入每行
    let mut row_count: u64 = 0;
    let mut col_names: Vec<String> = Vec::new();
    let mut first_json_row = true;
    let mut mysql_sql_row: Option<Vec<String>> = None;

    macro_rules! write_row {
        ($row_vals:expr) => {{
            if cancel.load(Ordering::Relaxed) { return Err("导出已取消".into()); }
            let vals: &[Option<String>] = $row_vals;
            match format.as_str() {
                "csv" => {
                    if row_count == 0 {
                        let hdr = col_names.iter().map(|c| csv_escape(&Some(c.clone()))).collect::<Vec<_>>().join(",");
                        write!(w, "{hdr}\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                    }
                    let line = vals.iter().map(csv_escape).collect::<Vec<_>>().join(",");
                    write!(w, "{line}\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                }
                "tsv" | "txt" => {
                    if row_count == 0 {
                        let hdr = col_names.iter().map(|c| c.replace('\t', " ")).collect::<Vec<_>>().join("\t");
                        write!(w, "{hdr}\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                    }
                    let line = vals.iter().map(|v| match v {
                        None => String::new(),
                        Some(s) => s.replace('\t', " ").replace(['\n', '\r'], " "),
                    }).collect::<Vec<_>>().join("\t");
                    write!(w, "{line}\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                }
                "markdown" => {
                    if row_count == 0 {
                        write!(w, "| {} |\n", col_names.join(" | ")).map_err(|e| format!("写入导出文件失败: {e}"))?;
                        write!(w, "| {} |\n", col_names.iter().map(|_| "---").collect::<Vec<_>>().join(" | ")).map_err(|e| format!("写入导出文件失败: {e}"))?;
                    }
                    let cells = vals.iter().map(|v| v.as_deref().unwrap_or("").replace('|', "\\|")).collect::<Vec<_>>().join(" | ");
                    write!(w, "| {cells} |\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                }
                "sql" => {
                    // 标识符引号与值转义按方言走，避免对 PG/SQLite/Oracle/MSSQL 等生成 MySQL 反引号+反斜杠的非法 dump
                    let q = |name: &str| strategies::quote_identifier(strategy, name);
                    let is_my = strategy == ExportStrategy::Mysql;
                    if row_count == 0 {
                        write!(w, "-- ----------------------------\n-- Records of {table}\n-- ----------------------------\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                        let transaction = strategies::transaction_begin(strategy);
                        if !transaction.is_empty() {
                            write!(w, "{transaction}")
                                .map_err(|e| format!("写入导出文件失败: {e}"))?;
                        }
                    }
                    let tbl_ref = q(&table);
                    let col_list = col_names.iter().map(|c| q(c)).collect::<Vec<_>>().join(", ");
                    let vstr = if is_my {
                        mysql_sql_row.take().ok_or("缺少无损 SQL 导出数据")?.join(", ")
                    } else {
                        vals.iter()
                            .map(|value| strategies::sql_value(strategy, value).unwrap_or_default())
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    write!(w, "INSERT INTO {tbl_ref} ({col_list}) VALUES ({vstr});\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                }
                "json" => {
                    let mut obj = serde_json::Map::new();
                    for (c, v) in col_names.iter().zip(vals.iter()) {
                        obj.insert(c.clone(), match v {
                            None    => serde_json::Value::Null,
                            Some(s) => serde_json::Value::String(s.clone()),
                        });
                    }
                    let line = serde_json::to_string(&serde_json::Value::Object(obj)).unwrap_or_default();
                    if !first_json_row { write!(w, ",\n").map_err(|e| format!("写入导出文件失败: {e}"))?; }
                    write!(w, "  {line}").map_err(|e| format!("写入导出文件失败: {e}"))?;
                    first_json_row = false;
                }
                "html" => {
                    if row_count == 0 {
                        for c in &col_names { write!(w, "<th>{}</th>", html_esc(c)).map_err(|e| format!("写入导出文件失败: {e}"))?; }
                        write!(w, "</tr>\n</thead>\n<tbody>\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                    }
                    write!(w, "<tr>").map_err(|e| format!("写入导出文件失败: {e}"))?;
                    for v in vals {
                        match v {
                            None    => write!(w, "<td></td>").map_err(|e| format!("写入导出文件失败: {e}"))?,
                            Some(s) => write!(w, "<td>{}</td>", html_esc(s)).map_err(|e| format!("写入导出文件失败: {e}"))?,
                        };
                    }
                    write!(w, "</tr>\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                }
                "excel" | "xls" | "xlsx" => {
                    if row_count == 0 {
                        write!(w, "<Row>").map_err(|e| format!("写入导出文件失败: {e}"))?;
                        for c in &col_names {
                            write!(w, "<Cell><Data ss:Type=\"String\">{}</Data></Cell>", xml_esc(c)).map_err(|e| format!("写入导出文件失败: {e}"))?;
                        }
                        write!(w, "</Row>\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                    }
                    write!(w, "<Row>").map_err(|e| format!("写入导出文件失败: {e}"))?;
                    for v in vals {
                        match v {
                            None => write!(w, "<Cell/>").map_err(|e| format!("写入导出文件失败: {e}"))?,
                            Some(s) => if is_plain_number(s) {
                                write!(w, "<Cell><Data ss:Type=\"Number\">{}</Data></Cell>", xml_esc(s)).map_err(|e| format!("写入导出文件失败: {e}"))?
                            } else {
                                write!(w, "<Cell><Data ss:Type=\"String\">{}</Data></Cell>", xml_esc(s)).map_err(|e| format!("写入导出文件失败: {e}"))?
                            },
                        };
                    }
                    write!(w, "</Row>\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                }
                "xml" => {
                    let tags: Vec<String> = col_names.iter().map(|c| xml_tag(c)).collect();
                    write!(w, "  <row>\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                    for (t, v) in tags.iter().zip(vals.iter()) {
                        match v {
                            None    => write!(w, "    <{t}/>\n").map_err(|e| format!("写入导出文件失败: {e}"))?,
                            Some(s) => write!(w, "    <{t}>{}</{t}>\n", xml_esc_val(s)).map_err(|e| format!("写入导出文件失败: {e}"))?,
                        };
                    }
                    write!(w, "  </row>\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
                }
                _ => {}
            }
            row_count += 1;
            if row_count == 1 || row_count % 1_000 == 0 {
                emit_progress(row_count, false, 0);
            }
        }};
    }

    let mut on_row =
        |columns: Vec<String>, values: Vec<Option<String>>, mysql_values: Option<Vec<String>>| {
            if col_names.is_empty() {
                col_names = columns;
            }
            mysql_sql_row = mysql_values;
            write_row!(&values);
            Ok::<(), String>(())
        };
    if !structure_only {
        let mysql_conn = mysql_export_session.as_mut().map(|(conn, _)| &mut *conn);
        let strategy_columns = strategies::run_query(
            strategy,
            &id,
            &config,
            password.as_deref(),
            &select_sql,
            &tagged_sql,
            &format,
            &where_prefix,
            where_clause.as_deref(),
            mysql_conn,
            &duck_pool,
            &ss_pool,
            &registry,
            &mut on_row,
        )
        .await?;
        drop(on_row);
        col_names = final_columns(col_names, strategy_columns);
    }

    if cancel.load(Ordering::Relaxed) {
        return Err("导出已取消".into());
    }

    // 4. 写文件尾
    match format.as_str() {
        "sql" => {
            // Oracle 不用 BEGIN/COMMIT 包裹（BEGIN 为 PL/SQL 块）；SET FOREIGN_KEY_CHECKS 仅 MySQL
            if row_count > 0 {
                if let Some(commit) = strategies::transaction_commit(strategy) {
                    write!(w, "{commit}").map_err(|e| format!("写入导出文件失败: {e}"))?;
                }
            }
            if strategy == ExportStrategy::Mysql {
                write!(w, "{}", strategies::mysql_sql_footer())
                    .map_err(|e| format!("写入导出文件失败: {e}"))?;
            }
        }
        "html" => {
            if row_count == 0 {
                // 没有数据行，仍需关闭表头
                for c in &col_names {
                    write!(w, "<th>{}</th>", html_esc(c))
                        .map_err(|e| format!("写入导出文件失败: {e}"))?;
                }
                write!(w, "</tr>\n</thead>\n<tbody>\n")
                    .map_err(|e| format!("写入导出文件失败: {e}"))?;
            }
            write!(w, "</tbody>\n</table>\n</body>\n</html>\n")
                .map_err(|e| format!("写入导出文件失败: {e}"))?;
        }
        "excel" | "xls" | "xlsx" => {
            if row_count == 0 && !col_names.is_empty() {
                write!(w, "<Row>").map_err(|e| format!("写入导出文件失败: {e}"))?;
                for c in &col_names {
                    write!(
                        w,
                        "<Cell><Data ss:Type=\"String\">{}</Data></Cell>",
                        xml_esc(c)
                    )
                    .map_err(|e| format!("写入导出文件失败: {e}"))?;
                }
                write!(w, "</Row>\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
            }
            write!(w, "</Table>\n</Worksheet>\n</Workbook>\n")
                .map_err(|e| format!("写入导出文件失败: {e}"))?;
        }
        "xml" => {
            let root = xml_tag(&table);
            write!(w, "</{root}>\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
        }
        "json" => {
            if row_count > 0 {
                write!(w, "\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
            }
            write!(w, "]\n").map_err(|e| format!("写入导出文件失败: {e}"))?;
        }
        _ => {}
    }

    if let Err(e) = w.flush() {
        return Err(format!("刷新文件失败: {e}"));
    }
    drop(w);
    if cancel.load(Ordering::Relaxed) {
        return Err("导出已取消".into());
    }
    staged.commit()?;
    let file_bytes = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    cleanup.completed = true;
    emit_progress(row_count, true, file_bytes);
    Ok(row_count)
}
