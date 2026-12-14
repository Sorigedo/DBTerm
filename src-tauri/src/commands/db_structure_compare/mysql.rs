use super::super::*;
use sqlx::Row;

pub(in crate::commands::db_extra) fn validate_sql_modes(
    source: &str,
    target: &str,
) -> Result<(), String> {
    for mode in ["NO_BACKSLASH_ESCAPES", "ANSI_QUOTES"] {
        let enabled = |value: &str| {
            value
                .split(',')
                .any(|entry| entry.trim().eq_ignore_ascii_case(mode))
        };
        if enabled(source) != enabled(target) {
            return Err(format!("源目标会话 {mode} 设置不一致，原始 DDL 的字面量或标识符解释不相同，已拒绝生成同步 SQL；请先统一会话 SQL 模式"));
        }
    }
    Ok(())
}

pub(in crate::commands::db_extra) fn database_signature(
    raw: &str,
    schema: &str,
) -> Result<String, String> {
    let prefix = format!("CREATE DATABASE {}", q_mysql(schema));
    let rest = raw
        .strip_prefix(&prefix)
        .ok_or("数据库原始定义格式异常，不能安全比较")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return Err("数据库原始定义格式异常".into());
    }
    Ok(rest.to_string())
}

pub(in crate::commands::db_extra) fn column_definition<'a>(
    raw: &'a str,
    column: &str,
) -> Result<&'a str, String> {
    let prefix = format!("  {} ", q_mysql(column));
    let line = raw
        .lines()
        .find(|line| line.starts_with(&prefix))
        .ok_or_else(|| format!("源 DDL 中找不到字段 {column} 的完整定义，已拒绝生成 ALTER"))?;
    Ok(line
        .trim_start()
        .strip_suffix(',')
        .unwrap_or(line.trim_start()))
}

pub(in crate::commands::db_extra) fn table_index_and_options(
    raw: &str,
    table: &str,
    columns: &[ColumnInfo],
) -> Result<(String, String), String> {
    let normalized = mysql_apply_ddl(raw, table, "`__DBTERM_TABLE__`")?;
    let column_prefixes: Vec<String> = columns
        .iter()
        .map(|column| format!("  {} ", q_mysql(&column.name)))
        .collect();
    let body = normalized
        .lines()
        .filter(|line| {
            !column_prefixes
                .iter()
                .any(|prefix| line.starts_with(prefix))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let (index_block, options) = body
        .split_once("\n) ")
        .ok_or_else(|| "SHOW CREATE TABLE 缺少表选项分界，已停止结构比较".to_string())?;
    let indexes = index_block
        .split_once('\n')
        .map(|(_, clauses)| clauses)
        .unwrap_or("");
    let mut indexes = indexes
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("PRIMARY KEY")
                || trimmed.starts_with("UNIQUE KEY")
                || trimmed.starts_with("KEY ")
            {
                line.replace(" USING BTREE", "")
            } else {
                line.to_string()
            }
        })
        .map(|line| line.trim().trim_end_matches(',').to_string())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    indexes.sort();
    let last = indexes.len().saturating_sub(1);
    let indexes = indexes
        .into_iter()
        .enumerate()
        .map(|(i, line)| if i < last { format!("{line},") } else { line })
        .collect::<Vec<_>>()
        .join("\n");
    Ok((indexes, options.to_string()))
}

pub(in crate::commands::db_extra) fn normalize_table_options(options: &str) -> String {
    let mut tokens = options.split_whitespace().peekable();
    let mut kept = Vec::new();
    while let Some(token) = tokens.next() {
        let upper = token.to_ascii_uppercase();
        if upper.starts_with("AUTO_INCREMENT=") || upper == "AUTO_INCREMENT" {
            if upper == "AUTO_INCREMENT" {
                if tokens.peek().is_some_and(|next| *next == "=") {
                    tokens.next();
                }
                if tokens
                    .peek()
                    .is_some_and(|next| next.chars().all(|c| c.is_ascii_digit()))
                {
                    tokens.next();
                }
            }
            continue;
        }
        kept.push(token);
    }
    kept.into_iter()
        .filter(|token| !token.to_ascii_uppercase().starts_with("ROW_FORMAT="))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(in crate::commands::db_extra) fn validate_definition_columns(
    raw: &str,
    names: &[String],
) -> Result<(), String> {
    let lines: Vec<_> = raw.lines().filter(|line| line.starts_with("  `")).collect();
    if lines.len() != names.len()
        || lines
            .iter()
            .zip(names)
            .any(|(line, name)| !line.starts_with(&format!("  {} ", q_mysql(name))))
    {
        return Err("字段元数据与原始 DDL 不完整或顺序不一致，已拒绝结构比对".into());
    }
    Ok(())
}

pub(in crate::commands::db_extra) async fn schema_compare_definition(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<
    (
        Vec<ColumnInfo>,
        String,
        sqlx::mysql::MySqlConnection,
        Option<std::sync::Arc<crate::db_tunnel::DbTunnel>>,
    ),
    String,
> {
    let (mut conn, tunnel) = mysql_connect(config, password).await?;
    sqlx::query("SET SESSION lock_wait_timeout=30")
        .execute(&mut conn)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::Executor::execute(&mut conn, sqlx::raw_sql("START TRANSACTION READ ONLY"))
        .await
        .map_err(|e| format!("建立结构读取事务失败: {e}"))?;
    let (cols, raw) = schema_compare_read(&mut conn, schema, table).await?;
    Ok((cols, raw, conn, tunnel))
}

pub(in crate::commands::db_extra) async fn schema_compare_read(
    conn: &mut sqlx::mysql::MySqlConnection,
    schema: &str,
    table: &str,
) -> Result<(Vec<ColumnInfo>, String), String> {
    let target = mysql_qualified(schema, table);
    sqlx::query(&format!("SELECT * FROM {target} LIMIT 0"))
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("锁定结构元数据失败: {e}"))?;
    let kind: String = sqlx::query_scalar("SELECT CAST(TABLE_TYPE AS CHAR) FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?")
        .bind(schema).bind(table).fetch_one(&mut *conn).await.map_err(|e| e.to_string())?;
    if kind != "BASE TABLE" {
        return Err("完整表结构对比不支持视图".into());
    }
    let triggers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE EVENT_OBJECT_SCHEMA=? AND EVENT_OBJECT_TABLE=?")
        .bind(schema).bind(table).fetch_one(&mut *conn).await.map_err(|e| e.to_string())?;
    if triggers != 0 {
        return Err("表存在触发器，当前完整结构对比尚未覆盖触发器定义，已拒绝声称完全一致或生成部分同步 SQL".into());
    }
    let raw = mysql_read_ddl(&mut *conn, &target).await?;
    let rows = sqlx::query("SELECT CAST(COLUMN_NAME AS CHAR CHARACTER SET utf8mb4),CAST(COLUMN_TYPE AS CHAR CHARACTER SET utf8mb4),CAST(IS_NULLABLE AS CHAR),CAST(COLUMN_KEY AS CHAR),CAST(COLUMN_DEFAULT AS CHAR) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? ORDER BY ORDINAL_POSITION")
        .bind(schema).bind(table).fetch_all(&mut *conn).await.map_err(|e| format!("读取完整字段信息失败: {e}"))?;
    let mut cols = Vec::new();
    for row in rows {
        cols.push(ColumnInfo {
            name: row.try_get(0).map_err(|e| e.to_string())?,
            data_type: row.try_get(1).map_err(|e| e.to_string())?,
            nullable: row.try_get::<String, _>(2).map_err(|e| e.to_string())? == "YES",
            key: row.try_get(3).map_err(|e| e.to_string())?,
            default_value: row.try_get(4).map_err(|e| e.to_string())?,
        });
    }
    validate_definition_columns(
        &raw,
        &cols.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
    )?;
    Ok((cols, raw))
}

pub(super) async fn database_definition(
    src: &ConnConfig,
    src_password: Option<&str>,
    src_schema: &str,
    dst: &ConnConfig,
    dst_password: Option<&str>,
    dst_schema: &str,
) -> Result<DatabaseDefinitionDiff, String> {
    let (mut source, _source_guard) = mysql_connect(src, src_password).await?;
    let (mut target, _target_guard) = mysql_connect(dst, dst_password).await?;
    let source_ddl: String = sqlx::query(&format!("SHOW CREATE DATABASE {}", q_mysql(src_schema)))
        .fetch_one(&mut source)
        .await
        .map_err(|e| format!("读取源数据库完整定义失败: {e}"))?
        .try_get(1)
        .map_err(|e| e.to_string())?;
    let target_ddl: String = sqlx::query(&format!("SHOW CREATE DATABASE {}", q_mysql(dst_schema)))
        .fetch_one(&mut target)
        .await
        .map_err(|e| format!("读取目标数据库完整定义失败: {e}"))?
        .try_get(1)
        .map_err(|e| e.to_string())?;
    let identical = database_signature(&source_ddl, src_schema)?
        == database_signature(&target_ddl, dst_schema)?;
    Ok(DatabaseDefinitionDiff {
        identical,
        source_ddl,
        target_ddl,
    })
}

pub(in crate::commands::db_extra) async fn structure_diff(
    _src_id: &str,
    src: &ConnConfig,
    src_password: Option<&str>,
    src_schema: &str,
    src_table: &str,
    _dst_id: &str,
    dst: &ConnConfig,
    dst_password: Option<&str>,
    dst_schema: &str,
    dst_table: &str,
    _ss_pool: &SsPool,
    _registry: &DriverRegistry,
) -> Result<StructureDiff, String> {
    let (cols_src, source_ddl, mut source_conn, _source_guard) =
        mysql_schema_compare_definition(src, src_password, src_schema, src_table).await?;
    let (cols_dst, target_ddl, mut target_conn, _target_guard) =
        mysql_schema_compare_definition(dst, dst_password, dst_schema, dst_table).await?;
    let source_sql_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
        .fetch_one(&mut source_conn)
        .await
        .map_err(|e| format!("读取源结构会话模式失败: {e}"))?;
    let target_sql_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
        .fetch_one(&mut target_conn)
        .await
        .map_err(|e| format!("读取目标结构会话模式失败: {e}"))?;
    validate_sql_modes(&source_sql_mode, &target_sql_mode)?;
    structure_diff_from_definition(
        cols_src,
        source_ddl,
        src_table,
        cols_dst,
        target_ddl,
        dst_schema,
        dst_table,
        &target_sql_mode,
    )
}

pub(in crate::commands::db_extra) fn structure_diff_from_definition(
    cols_src: Vec<ColumnInfo>,
    source_ddl: String,
    src_table: &str,
    cols_dst: Vec<ColumnInfo>,
    target_ddl: String,
    dst_schema: &str,
    dst_table: &str,
    target_sql_mode: &str,
) -> Result<StructureDiff, String> {
    let sf = 1;
    let mut mysql_definitions = None;
    let mut table_options = None;
    let mut alter_block_reason = None;
    if sf == 1 {
        let (source_indexes, source_options) =
            table_index_and_options(&source_ddl, &src_table, &cols_src)?;
        let (target_indexes, target_options) =
            table_index_and_options(&target_ddl, &dst_table, &cols_dst)?;
        let mut table_definition_diffs = Vec::new();
        if source_indexes != target_indexes {
            table_definition_diffs.push(TableOptionsDiff {
                kind: "索引和约束".into(),
                source: source_indexes,
                target: target_indexes,
            });
        }
        if normalize_table_options(&source_options) != normalize_table_options(&target_options) {
            table_definition_diffs.push(TableOptionsDiff {
                kind: "表选项".into(),
                source: source_options,
                target: target_options,
            });
        }
        if !table_definition_diffs.is_empty() {
            table_options = Some(TableOptionsDiff {
                kind: table_definition_diffs
                    .iter()
                    .map(|d| d.kind.as_str())
                    .collect::<Vec<_>>()
                    .join("、"),
                source: table_definition_diffs
                    .iter()
                    .map(|d| format!("【{}】\n{}", d.kind, d.source))
                    .collect::<Vec<_>>()
                    .join("\n\n"),
                target: table_definition_diffs
                    .iter()
                    .map(|d| format!("【{}】\n{}", d.kind, d.target))
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            });
            alter_block_reason = Some("索引、约束或表选项不同。已继续显示列级差异；因当前 ALTER 生成器尚未同步这些表级定义，已禁用部分 SQL。".to_string());
        }
        mysql_definitions = Some((source_ddl, target_ddl));
        let common_source: Vec<String> = cols_src
            .iter()
            .filter(|s| {
                cols_dst
                    .iter()
                    .any(|d| d.name.eq_ignore_ascii_case(&s.name))
            })
            .map(|c| c.name.to_ascii_lowercase())
            .collect();
        let common_target: Vec<String> = cols_dst
            .iter()
            .filter(|d| {
                cols_src
                    .iter()
                    .any(|s| s.name.eq_ignore_ascii_case(&d.name))
            })
            .map(|c| c.name.to_ascii_lowercase())
            .collect();
        if common_source != common_target {
            return Err(
                "源目标列顺序不同，当前对比器不能安全保持原列顺序，已拒绝生成不完整 ALTER".into(),
            );
        }
        let mut saw_new_column = false;
        for column in &cols_src {
            if cols_dst
                .iter()
                .any(|existing| existing.name.eq_ignore_ascii_case(&column.name))
            {
                if saw_new_column {
                    return Err("新增列位于已有列之前，当前对比器不能安全保持源列顺序，已拒绝生成不完整 ALTER".into());
                }
            } else {
                saw_new_column = true;
            }
        }
    }

    use std::collections::HashMap;
    let mysql_names = sf == 1;
    let key = |name: &str| {
        if mysql_names {
            name.to_ascii_lowercase()
        } else {
            name.to_string()
        }
    };
    let map_src: HashMap<String, &ColumnInfo> =
        cols_src.iter().map(|c| (key(&c.name), c)).collect();
    let map_dst: HashMap<String, &ColumnInfo> =
        cols_dst.iter().map(|c| (key(&c.name), c)).collect();

    let mut added: Vec<ColumnInfo> = Vec::new();
    let mut removed: Vec<ColumnInfo> = Vec::new();
    let mut modified: Vec<ColumnChange> = Vec::new();

    // src 有 → dst 需要 ADD 或 MODIFY
    for col_src in &cols_src {
        if let Some(&col_dst) = map_dst.get(&key(&col_src.name)) {
            let exact_definition_changed = if let Some((source, target)) = &mysql_definitions {
                column_definition(source, &col_src.name)?
                    != column_definition(target, &col_dst.name)?
            } else {
                false
            };
            if exact_definition_changed
                || col_src.data_type != col_dst.data_type
                || col_src.nullable != col_dst.nullable
                || col_src.default_value != col_dst.default_value
            {
                modified.push(ColumnChange {
                    name: col_src.name.clone(),
                    before: col_dst.clone(), // dst 当前状态
                    after: col_src.clone(),  // src 目标状态
                    before_definition: mysql_definitions
                        .as_ref()
                        .map(|(_, target)| {
                            column_definition(target, &col_dst.name).map(str::to_string)
                        })
                        .transpose()?,
                    after_definition: mysql_definitions
                        .as_ref()
                        .map(|(source, _)| {
                            column_definition(source, &col_src.name).map(str::to_string)
                        })
                        .transpose()?,
                });
            }
        } else {
            added.push(col_src.clone());
        }
    }

    // dst 有但 src 无 → DROP（高危）
    for col_dst in &cols_dst {
        if !map_src.contains_key(&key(&col_dst.name)) {
            removed.push(col_dst.clone());
        }
    }

    let danger_drops: Vec<String> = removed.iter().map(|c| c.name.clone()).collect();

    // 生成 ALTER SQL（针对 dst 表，按 dst 方言）
    let alter_sql = {
        let (source_ddl, _) = mysql_definitions
            .as_ref()
            .ok_or("缺少已验证的源表完整定义")?;
        let ds = &dst_schema;
        let target = if ds.is_empty() {
            q_mysql(&dst_table)
        } else {
            format!("{}.{}", q_mysql(ds), q_mysql(&dst_table))
        };
        let mut parts: Vec<String> = Vec::new();
        for col in &added {
            parts.push(format!(
                "ADD COLUMN {}",
                column_definition(&source_ddl, &col.name)?
            ));
        }
        for ch in &modified {
            parts.push(format!(
                "MODIFY COLUMN {}",
                column_definition(&source_ddl, &ch.name)?
            ));
        }
        for col in &removed {
            parts.push(format!("DROP COLUMN {}", q_mysql(&col.name)));
        }
        if parts.is_empty() || table_options.is_some() {
            String::new()
        } else {
            format!("-- 目标会话前置条件：@@SESSION.sql_mode = '{target_sql_mode}'；请先核验，禁止在转义规则不同的会话直接执行\nALTER TABLE {target}\n  {};", parts.join(",\n  "))
        }
    };

    Ok(StructureDiff {
        added,
        removed,
        modified,
        alter_sql,
        danger_drops,
        table_options,
        alter_block_reason,
    })
}
