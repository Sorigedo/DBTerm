use super::super::*;

pub(super) struct SameEngineRequest<'a> {
    pub(super) src_config: &'a ConnConfig,
    pub(super) src_pwd: Option<&'a str>,
    pub(super) src_id: &'a str,
    pub(super) src_schema: &'a str,
    pub(super) src_table: &'a str,
    pub(super) dst_config: &'a ConnConfig,
    pub(super) dst_pwd: Option<&'a str>,
    pub(super) dst_id: &'a str,
    pub(super) dst_schema: &'a str,
    pub(super) dst_table: &'a str,
    pub(super) strategy: &'a str,
    pub(super) do_structure: bool,
    pub(super) do_data: bool,
    pub(super) clear_before: bool,
    pub(super) sel_cols: Option<&'a [String]>,
    pub(super) map_dst_cols: Option<&'a [String]>,
    pub(super) where_sql: &'a str,
    pub(super) row_limit: u64,
    pub(super) error_mode: &'a str,
    pub(super) ss_pool: &'a SsPool,
    pub(super) registry: &'a DriverRegistry,
    pub(super) app_handle: &'a tauri::AppHandle,
}

pub(super) trait SameEngineStrategy {
    fn quote_identifier(&self, value: &str) -> String;
    fn table_ref(&self, schema: &str, table: &str) -> String;
    fn select_parts(&self, row_limit: u64) -> (String, String);
    fn table_exists_sql(&self, schema: &str, table: &str) -> String;
    fn rename_backup_sql(&self, target_ref: &str, backup_ref: &str, backup_table: &str) -> String;
    fn restore_backup_sql(&self, backup_ref: &str, target_ref: &str, target_table: &str) -> String;
    fn is_numeric_type(&self, data_type: &str) -> bool;
    fn insert_value(&self, value: Option<&str>, numeric: bool) -> String;

    async fn get_columns(
        &self,
        id: &str,
        config: &ConnConfig,
        password: Option<&str>,
        schema: &str,
        table: &str,
        ss_pool: &SsPool,
        registry: &DriverRegistry,
    ) -> Result<Vec<ColumnInfo>, String>;

    async fn run_query(
        &self,
        id: &str,
        config: &ConnConfig,
        password: Option<&str>,
        sql: &str,
        ss_pool: &SsPool,
        registry: &DriverRegistry,
    ) -> Result<crate::models::QueryResult, String>;

    async fn create_target_from_source(
        &self,
        src_id: &str,
        src_config: &ConnConfig,
        src_password: Option<&str>,
        source_schema: &str,
        source_table: &str,
        dst_config: &ConnConfig,
        dst_password: Option<&str>,
        target_schema: &str,
        target_table: &str,
        dst_id: &str,
        ss_pool: &SsPool,
        registry: &DriverRegistry,
    ) -> Result<(), String>;

    async fn cleanup_created_target(
        &self,
        id: &str,
        config: &ConnConfig,
        password: Option<&str>,
        target_ref: &str,
        ss_pool: &SsPool,
        registry: &DriverRegistry,
    ) -> Option<String>;

    async fn cleanup_partial_create(
        &self,
        _id: &str,
        _config: &ConnConfig,
        _password: Option<&str>,
        _target_ref: &str,
        _ss_pool: &SsPool,
        _registry: &DriverRegistry,
    ) -> Option<String> {
        None
    }

    async fn count_rows(
        &self,
        _id: &str,
        _config: &ConnConfig,
        _password: Option<&str>,
        _target_ref: &str,
        _ss_pool: &SsPool,
        _registry: &DriverRegistry,
    ) -> Option<u64> {
        None
    }

    fn backup_cleanup_error(&self, _backup_ref: &str, _error: &str) -> Option<String> {
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn migrate<S: SameEngineStrategy>(
    engine: &S,
    request: SameEngineRequest<'_>,
) -> Result<MigrateResult, String> {
    let SameEngineRequest {
        src_config,
        src_pwd,
        src_id,
        src_schema,
        src_table,
        dst_config,
        dst_pwd,
        dst_id,
        dst_schema,
        dst_table,
        strategy,
        do_structure,
        do_data,
        clear_before,
        sel_cols,
        map_dst_cols,
        where_sql,
        row_limit,
        error_mode,
        ss_pool,
        registry,
        app_handle,
    } = request;
    let start = Instant::now();
    let same_conn = src_id == dst_id;
    let src_ref = engine.table_ref(src_schema, src_table);
    let dst_ref = engine.table_ref(dst_schema, dst_table);
    if same_conn
        && src_schema.eq_ignore_ascii_case(dst_schema)
        && src_table.eq_ignore_ascii_case(dst_table)
    {
        return Err("源表与目标表在同一连接中同名，已拒绝迁移以保护源表".into());
    }
    let mut errors: Vec<String> = Vec::new();
    let emit_progress = |stage: &str, total_rows: u64, migrated_rows: u64| {
        #[derive(serde::Serialize, Clone)]
        struct Progress {
            stage: String,
            total_rows: u64,
            migrated_rows: u64,
        }
        let _ = app_handle.emit(
            "migrate_progress",
            Progress {
                stage: stage.to_string(),
                total_rows,
                migrated_rows,
            },
        );
    };

    let exists = !engine
        .run_query(
            dst_id,
            dst_config,
            dst_pwd,
            &engine.table_exists_sql(dst_schema, dst_table),
            ss_pool,
            registry,
        )
        .await?
        .rows
        .is_empty();
    if strategy == "skip" && exists {
        return Ok(MigrateResult {
            total_rows: 0,
            migrated_rows: 0,
            skipped_rows: 0,
            failed_rows: 0,
            elapsed_ms: start.elapsed().as_millis() as u64,
            errors: vec!["目标表已存在，按「跳过」策略未迁移".into()],
        });
    }

    // 源列：用于列名、跨连接建表、INSERT 时按类型决定是否加引号
    let cols = engine
        .get_columns(
            src_id, src_config, src_pwd, src_schema, src_table, ss_pool, registry,
        )
        .await?;
    let col_names: Vec<String> = match sel_cols {
        Some(sc) => sc.to_vec(),
        None => cols.iter().map(|c| c.name.clone()).collect(),
    };
    // map_dst_cols 提供列名映射时，INSERT 目标列用目标名，SELECT 源列用源名
    let dst_col_names: Vec<String> = match map_dst_cols {
        Some(dc) => dc.to_vec(),
        None => col_names.clone(),
    };
    let src_col_list = col_names
        .iter()
        .map(|c| engine.quote_identifier(c))
        .collect::<Vec<_>>()
        .join(", ");
    let dst_col_list = dst_col_names
        .iter()
        .map(|c| engine.quote_identifier(c))
        .collect::<Vec<_>>()
        .join(", ");

    // 行数上限（按方言）：前缀(SQLServer TOP) / 后缀(Oracle FETCH / ClickHouse LIMIT)
    let (sel_prefix, sel_suffix) = engine.select_parts(row_limit);

    // ── 结构 ──
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let mut same_engine_bak: Option<String> = None; // replace 策略下的备份表引用
    if do_structure && (!exists || strategy == "replace") {
        if exists && strategy == "replace" {
            // RENAME 旧表为备份（加时间戳防并发冲突），建表失败时还原
            let bak_table = format!("__mig_bak_{}_{}", dst_table, ts);
            let bak_ref = engine.table_ref(dst_schema, &bak_table);
            let rename_sql = engine.rename_backup_sql(&dst_ref, &bak_ref, &bak_table);
            if engine
                .run_query(
                    dst_id,
                    dst_config,
                    dst_pwd,
                    &engine.table_exists_sql(dst_schema, &bak_table),
                    ss_pool,
                    registry,
                )
                .await?
                .rows
                .len()
                > 0
            {
                return Err(format!(
                    "迁移备份表 {bak_ref} 已存在；为保护旧数据，拒绝删除或覆盖"
                ));
            }
            engine
                .run_query(dst_id, dst_config, dst_pwd, &rename_sql, ss_pool, registry)
                .await
                .map_err(|e| format!("备份旧表失败: {e}"))?;
            same_engine_bak = Some(bak_ref);
        }
        let create_result: Result<(), String> = (async {
            if !same_conn {
                let source_schema = if src_schema.is_empty() {
                    src_config.database.as_deref().unwrap_or("")
                } else {
                    src_schema
                };
                let target_schema = if dst_schema.is_empty() {
                    dst_config.database.as_deref().unwrap_or("")
                } else {
                    dst_schema
                };
                engine
                    .create_target_from_source(
                        src_id,
                        src_config,
                        src_pwd,
                        source_schema,
                        src_table,
                        dst_config,
                        dst_pwd,
                        target_schema,
                        dst_table,
                        dst_id,
                        ss_pool,
                        registry,
                    )
                    .await?;
            }
            Ok(())
        })
        .await;
        if let Err(e) = create_result {
            let cleanup_error = engine
                .cleanup_partial_create(dst_id, dst_config, dst_pwd, &dst_ref, ss_pool, registry)
                .await;
            // 建表失败 → 还原备份
            let restore_error = if let Some(ref bak_ref) = same_engine_bak {
                let restore_sql = engine.restore_backup_sql(bak_ref, &dst_ref, dst_table);
                engine
                    .run_query(dst_id, dst_config, dst_pwd, &restore_sql, ss_pool, registry)
                    .await
                    .err()
            } else {
                None
            };
            let mut message = e;
            if let Some(cleanup_error) = cleanup_error {
                message.push_str(&format!("; {cleanup_error}"));
            }
            if let Some(restore_error) = restore_error {
                message.push_str(&format!(
                    "; 旧表恢复失败，目标状态未确认，请手工核对: {restore_error}"
                ));
            }
            return Err(message);
        }
    }

    // 本次迁移是否新建了目标表结构（CTAS / CREATE 均以源列名建表）
    let structure_created = do_structure && (!exists || strategy == "replace");

    // TRUNCATE 在「清空重写」且本次未新建表结构时执行（新建的表本就为空）。
    // 不依赖 exists 探测（探测可能因瞬时失败返回 false），直接执行并上抛错误：
    // 表不存在时 TRUNCATE 报错是正确行为——告知用户需先建表。
    if clear_before && !structure_created {
        engine
            .run_query(
                dst_id,
                dst_config,
                dst_pwd,
                &format!("TRUNCATE TABLE {dst_ref}"),
                ss_pool,
                registry,
            )
            .await
            .map_err(|e| format!("清空目标表失败: {e}"))?;
    }

    // ── 数据 ──
    let mut migrated: u64 = 0;
    let mut failed: u64 = 0;
    let mut src_total: u64 = 0; // 跨连接路径下源端总行数（用于统计 stop 中止后未处理的行）
                                // INSERT 目标列名：新建表带源列名 → 用源名；写入已有外部表才用映射后的目标名
    let insert_col_list = if structure_created {
        &src_col_list
    } else {
        &dst_col_list
    };

    // 列重命名（map_dst_cols）与 structure_created（CTAS 以源列名建表）不兼容：
    // CTAS 无法在建表时重命名列，继续执行将静默丢失用户配置的目标列名映射。
    if structure_created && map_dst_cols.is_some() {
        return Err("同引擎迁移的「建表+数据」模式不支持列重命名：CTAS 以源列名建表，列映射无法生效。请先手动建好目标表，再选「仅数据」模式并配置列映射。".into());
    }

    if do_data {
        emit_progress("migrating", 0, 0);
        let sel = if sel_cols.is_some() {
            src_col_list.clone()
        } else {
            "*".to_string()
        };
        if same_conn {
            // 服务端 INSERT ... SELECT，零数据往返、类型零损失
            // ClickHouse 的 INSERT...SELECT 不返回 rows_affected，需要前后差值补偿；
            // Oracle / SQL Server 返回可靠的 rows_affected，无需 COUNT 扫描。
            let pre_count = engine
                .count_rows(dst_id, dst_config, dst_pwd, &dst_ref, ss_pool, registry)
                .await;
            let sql = format!("INSERT INTO {dst_ref} ({insert_col_list}) SELECT {sel_prefix}{sel} FROM {src_ref}{where_sql}{sel_suffix}");
            let r = engine
                .run_query(dst_id, dst_config, dst_pwd, &sql, ss_pool, registry)
                .await
                .map_err(|e| format!("迁移数据失败: {e}"))?;
            migrated = r.rows_affected;
            if migrated == 0 {
                if let Some(pre) = pre_count {
                    // pre_count 成功时才用差值补偿，失败则 migrated 维持 0（不虚报）
                    let post = engine
                        .count_rows(dst_id, dst_config, dst_pwd, &dst_ref, ss_pool, registry)
                        .await
                        .unwrap_or(pre);
                    migrated = post.saturating_sub(pre);
                }
            }
            emit_progress("migrating", migrated, migrated);
        } else {
            // 跨连接：读源行 + 分批 INSERT（按列类型决定数值不加引号 / 文本加引号转义）
            let read_sql =
                format!("SELECT {sel_prefix}{sel} FROM {src_ref}{where_sql}{sel_suffix}");
            let src_rows = match engine
                .run_query(src_id, src_config, src_pwd, &read_sql, ss_pool, registry)
                .await
            {
                Ok(rows) => rows,
                Err(e) => {
                    if structure_created {
                        let cleanup_error = engine
                            .cleanup_created_target(
                                dst_id, dst_config, dst_pwd, &dst_ref, ss_pool, registry,
                            )
                            .await;
                        if let Some(ref bak_ref) = same_engine_bak {
                            let restore = engine.restore_backup_sql(bak_ref, &dst_ref, dst_table);
                            if let Err(restore_error) = engine
                                .run_query(dst_id, dst_config, dst_pwd, &restore, ss_pool, registry)
                                .await
                            {
                                return Err(format!("读取源数据失败: {e}; 旧表恢复失败，目标状态未确认，请手工核对: {restore_error}"));
                            }
                        }
                        if let Some(cleanup_error) = cleanup_error {
                            return Err(format!("读取源数据失败: {e}; {cleanup_error}"));
                        }
                    }
                    return Err(format!("读取源数据失败: {e}"));
                }
            };
            src_total = src_rows.rows.len() as u64;
            let numeric: Vec<bool> = col_names
                .iter()
                .map(|n| {
                    let data_type = cols
                        .iter()
                        .find(|c| &c.name == n)
                        .map(|c| c.data_type.as_str())
                        .unwrap_or("");
                    engine.is_numeric_type(data_type)
                })
                .collect();
            'batch: for batch in src_rows.rows.chunks(500) {
                let values = batch
                    .iter()
                    .map(|row| {
                        let vs = row
                            .iter()
                            .enumerate()
                            .map(|(i, value)| {
                                engine.insert_value(
                                    value.as_deref(),
                                    *numeric.get(i).unwrap_or(&false),
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        format!("({vs})")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                match engine
                    .run_query(
                        dst_id,
                        dst_config,
                        dst_pwd,
                        &format!("INSERT INTO {dst_ref} ({insert_col_list}) VALUES {values}"),
                        ss_pool,
                        registry,
                    )
                    .await
                {
                    Ok(_) => {
                        migrated += batch.len() as u64;
                        emit_progress("migrating", src_total, migrated);
                    }
                    Err(e) => {
                        failed += batch.len() as u64;
                        errors.push(format!("批量插入失败: {e}"));
                        if error_mode == "stop" {
                            if structure_created {
                                let cleanup_error = engine
                                    .cleanup_created_target(
                                        dst_id, dst_config, dst_pwd, &dst_ref, ss_pool, registry,
                                    )
                                    .await;
                                if let Some(ref bak_ref) = same_engine_bak {
                                    let restore =
                                        engine.restore_backup_sql(bak_ref, &dst_ref, dst_table);
                                    if let Err(restore_error) = engine
                                        .run_query(
                                            dst_id, dst_config, dst_pwd, &restore, ss_pool,
                                            registry,
                                        )
                                        .await
                                    {
                                        return Err(format!("批量插入失败: {e}; 旧表恢复失败，目标状态未确认，请手工核对: {restore_error}"));
                                    }
                                }
                                if let Some(cleanup_error) = cleanup_error {
                                    return Err(format!("批量插入失败: {e}; {cleanup_error}"));
                                }
                            }
                            break 'batch;
                        }
                    }
                }
            }
        }
    }

    emit_progress(
        "done",
        if src_total > 0 {
            src_total
        } else {
            migrated + failed
        },
        migrated,
    );

    // replace 策略数据传输完成后：全部成功则删备份，有失败则忽略（部分数据已写入，不回滚到旧状态）
    if let Some(ref bak_ref) = same_engine_bak {
        if failed == 0 {
            if let Err(e) = engine
                .run_query(
                    dst_id,
                    dst_config,
                    dst_pwd,
                    &format!("DROP TABLE IF EXISTS {bak_ref}"),
                    ss_pool,
                    registry,
                )
                .await
            {
                if let Some(message) = engine.backup_cleanup_error(bak_ref, &e) {
                    return Err(message);
                }
            }
        }
        // failed > 0：保留备份供用户手动恢复，不自动还原（部分行已写入新表，还原会静默丢失新增行）
    }

    // stop 模式中途 break 后剩余未处理的行计入 skipped，使前端能区分「完成」与「中止」
    let skipped = src_total.saturating_sub(migrated + failed);
    let total = if src_total > 0 {
        src_total
    } else {
        migrated + failed
    };
    Ok(MigrateResult {
        total_rows: total,
        migrated_rows: migrated,
        skipped_rows: skipped,
        failed_rows: failed,
        elapsed_ms: start.elapsed().as_millis() as u64,
        errors,
    })
}
