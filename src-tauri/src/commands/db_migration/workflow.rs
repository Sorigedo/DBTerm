use super::super::*;

pub(in crate::commands::db_extra) async fn db_migrate_table_impl(
    src_id: String,
    src_schema: String,
    src_table: String,
    dst_id: String,
    dst_schema: String,
    dst_table: String,
    strategy: String,
    batch_size: u64,
    options: Option<MigrateOptions>,
    app_handle: tauri::AppHandle,
    storage: State<'_, StorageState>,
    duck_pool: State<'_, DuckPool>,
    registry: State<'_, super::super::super::driver::DriverRegistry>,
    ss_pool: State<'_, SsPool>,
) -> Result<MigrateResult, String> {
    validate_ident(&src_table)?;
    validate_ident(&dst_table)?;
    if !src_schema.is_empty() {
        validate_ident(&src_schema)?;
    }
    if !dst_schema.is_empty() {
        validate_ident(&dst_schema)?;
    }

    // ── 解析高级选项 ──────────────────────────────────────────────────────────
    let opts = options.unwrap_or_default();
    let conflict = opts.conflict_mode.clone().unwrap_or_else(|| "error".into());
    let content = opts.content.clone().unwrap_or_else(|| "both".into());
    let error_mode = opts.error_mode.clone().unwrap_or_else(|| "stop".into());
    let disable_fk = opts.disable_fk.unwrap_or(false);
    let use_tx = opts.use_transaction.unwrap_or(false);
    let row_limit = opts.row_limit.unwrap_or(0);
    let where_clause = opts.where_clause.clone().filter(|w| !w.trim().is_empty());
    if let Some(ref w) = where_clause {
        validate_where(w)?;
    }

    // 列映射：源列 / 目标列；未提供则迁移全部列（1:1）
    let (sel_cols, map_dst_cols): (Option<Vec<String>>, Option<Vec<String>>) =
        match &opts.column_map {
            Some(m) if !m.is_empty() => {
                for p in m {
                    validate_ident(&p[0])?;
                    validate_ident(&p[1])?;
                }
                (
                    Some(m.iter().map(|p| p[0].clone()).collect()),
                    Some(m.iter().map(|p| p[1].clone()).collect()),
                )
            }
            _ => (None, None),
        };

    if sel_cols.is_some() && content != "data" {
        return Err("列映射与原样复制源表结构不兼容；请先创建目标表，再选择「仅数据」迁移".into());
    }

    let do_structure = content != "data"; // 创建/重建目标表结构
    let do_data = content != "structure"; // 写入数据
                                          // 仅数据时，覆盖/截断都表现为「先清空再写入」
    let clear_before_insert = (strategy == "truncate") || (strategy == "replace" && !do_structure);

    let where_sql = where_clause
        .as_ref()
        .map(|w| format!(" WHERE {w}"))
        .unwrap_or_default();
    let limit_sql = if row_limit > 0 {
        format!(" LIMIT {row_limit}")
    } else {
        String::new()
    };

    let start = Instant::now();
    let batch = batch_size.max(1).min(10_000);

    let (src_config, src_pwd) = load_conn(&src_id, &storage).await?;
    let (dst_config, dst_pwd) = load_conn(&dst_id, &storage).await?;
    ensure_writable(&dst_config)?; // 迁移写入目标连接，目标只读则拒绝

    let route_class = super::migration_route_class(&src_config.conn_type, &dst_config.conn_type);
    if route_class == "mysql-pair-preflight" {
        super::strategies::mysql::validate_safe_pair(
            &src_config,
            src_pwd.as_deref(),
            &dst_config,
            dst_pwd.as_deref(),
            &src_schema,
            &src_table,
            &dst_schema,
            &dst_table,
            &strategy,
            do_structure,
            do_data,
            clear_before_insert,
            sel_cols.is_some(),
            disable_fk,
            &error_mode,
            &conflict,
            use_tx,
        )
        .await?;
    }

    // 同引擎（Oracle / SQL Server / ClickHouse）迁移走专用路径：
    // 同连接用服务端 CTAS + INSERT...SELECT（零数据往返、类型零损失）；跨连接读+写。
    if route_class == "same-engine-special" {
        let same_conn = src_id == dst_id;
        if do_structure {
            return Err("Oracle / SQL Server / ClickHouse 当前不提供可证明完整保真的结构迁移，已拒绝 CTAS/SELECT INTO 降级路径；请使用数据库原生备份/恢复工具".into());
        }
        if !same_engine_structure_copy_allowed(same_conn, do_structure) {
            return Err("同一连接的结构迁移不提供 CTAS/SELECT INTO 降级路径；为保证索引、约束、默认值等结构保真，请使用数据库原生备份/恢复工具".into());
        }
        if same_conn
            && !same_engine_migration_is_single_atomic_statement(
                true,
                &strategy,
                do_structure,
                do_data,
                clear_before_insert,
            )
        {
            return Err("该数据库引擎的迁移步骤无法由当前连接包成一个已验证的原子语句；为避免留下半成品，当前仅允许同一连接、仅数据、追加模式，其他操作请使用数据库原生备份/恢复工具".into());
        }
        if !same_conn
            && !same_engine_cross_connection_supported(&src_config.conn_type, &dst_config.conn_type)
        {
            return Err("源和目标必须是同一种数据库引擎，已拒绝跨类型迁移".into());
        }
        // Oracle / SQL Server / ClickHouse 同引擎路径暂未实现冲突合并（各方言 MERGE 语法差异大）。
        // 明确拒绝而非静默忽略，避免用户误以为「忽略冲突 / UPSERT」策略已生效。
        if conflict != "error" {
            return Err("Oracle / SQL Server / ClickHouse 迁移暂不支持「忽略冲突 / 按主键更新」，请将冲突处理改为「报错中止」".into());
        }
        return super::migrate_same_engine(
            &src_config.conn_type,
            super::same_engine::SameEngineRequest {
                src_config: &src_config,
                src_pwd: src_pwd.as_deref(),
                src_id: &src_id,
                src_schema: &src_schema,
                src_table: &src_table,
                dst_config: &dst_config,
                dst_pwd: dst_pwd.as_deref(),
                dst_id: &dst_id,
                dst_schema: &dst_schema,
                dst_table: &dst_table,
                strategy: &strategy,
                do_structure,
                do_data,
                clear_before: clear_before_insert,
                sel_cols: sel_cols.as_deref(),
                map_dst_cols: map_dst_cols.as_deref(),
                where_sql: &where_sql,
                row_limit,
                error_mode: &error_mode,
                ss_pool: &ss_pool,
                registry: &registry,
                app_handle: &app_handle,
            },
        )
        .await;
    }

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

    // ── 0. 大表流式直传：MySQL / PostgreSQL / SQLite，游标边读边写，内存恒定 ──────────
    // 仅覆盖常规策略（replace/truncate/append/skip）+ 无列映射；其余组合走下方一次性读取。
    // 镜像/影子表策略已在后续分支处理，此处 strategy 匹配自然排除它们。
    let can_stream = super::migration_stream_pair_eligible(
        &src_config.conn_type,
        &dst_config.conn_type,
        sel_cols.is_some(),
        do_data,
        &strategy,
    );
    if can_stream {
        emit_progress("reading", 0, 0);
        let batch_usize = batch as usize;
        let skip_errors = error_mode == "skip";
        let skip_result = |est: u64| MigrateResult {
            total_rows: est,
            migrated_rows: 0,
            skipped_rows: est,
            failed_rows: 0,
            elapsed_ms: start.elapsed().as_millis() as u64,
            errors: vec![],
        };

        match super::migration_source_strategy(&src_config.conn_type) {
            super::MigrationDbStrategy::Mysql
            | super::MigrationDbStrategy::MariaDb
            | super::MigrationDbStrategy::TiDb
            | super::MigrationDbStrategy::OceanBase => {
                let dst_is_mysql = matches!(
                    dst_config.conn_type,
                    ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
                );
                let can_like = false;
                let source = super::strategies::mysql::open_stream_source(
                    &src_config,
                    src_pwd.as_deref(),
                    &src_schema,
                    &src_table,
                    dst_is_mysql,
                    do_structure,
                    do_data,
                )
                .await?;
                let mut src_conn = source.conn;
                let _g = source.guard;
                let src = source.source_ref;
                let col_names = source.column_names;
                let col_types = source.column_types;
                let (stream_names, stream_types) = super::select_migration_stream_columns(
                    &col_names,
                    &col_types,
                    sel_cols.as_deref(),
                )?;
                let target_names = map_dst_cols.as_deref().unwrap_or(&stream_names);
                let total_est = source.total_estimate;
                let source_sql_mode = source.sql_mode;
                let native_ddl = source.native_ddl;
                let setup = match open_stream_dst(
                    &dst_config,
                    dst_pwd.as_deref(),
                    &dst_schema,
                    &dst_table,
                    &strategy,
                    do_structure,
                    clear_before_insert,
                    disable_fk,
                    use_tx,
                    target_names,
                    &stream_types,
                    can_like,
                    &src,
                    &src_config.conn_type,
                    &src_table,
                    native_ddl.as_deref(),
                    source_sql_mode.as_deref(),
                )
                .await?
                {
                    None => {
                        emit_progress("done", total_est, 0);
                        return Ok(skip_result(total_est));
                    }
                    Some(s) => s,
                };
                let sel = super::strategies::mysql::stream_select_sql(
                    &src,
                    &stream_names,
                    &stream_types,
                    dst_is_mysql,
                    &where_sql,
                    &limit_sql,
                )?;
                let stream = super::strategies::mysql::stream_rows(&mut src_conn, &sel, do_data);
                let result = drive_stream(
                    stream,
                    setup,
                    target_names,
                    &conflict,
                    skip_errors,
                    use_tx,
                    disable_fk,
                    batch_usize,
                    total_est,
                    &emit_progress,
                    start,
                )
                .await;
                return result;
            }
            super::MigrationDbStrategy::Postgres
            | super::MigrationDbStrategy::KingBase
            | super::MigrationDbStrategy::OpenGauss => {
                let source = super::strategies::postgres::open_stream_source(
                    &src_config,
                    src_pwd.as_deref(),
                    &src_schema,
                    &src_table,
                )
                .await?;
                let mut src_conn = source.conn;
                let _g = source.guard;
                let src = source.source_ref;
                let col_names = source.column_names;
                let col_types = source.column_types;
                let (stream_names, stream_types) = super::select_migration_stream_columns(
                    &col_names,
                    &col_types,
                    sel_cols.as_deref(),
                )?;
                let target_names = map_dst_cols.as_deref().unwrap_or(&stream_names);
                let total_est = source.total_estimate;
                let can_like = matches!(
                    dst_config.conn_type,
                    ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss
                ) && src_id == dst_id;
                let setup = match open_stream_dst(
                    &dst_config,
                    dst_pwd.as_deref(),
                    &dst_schema,
                    &dst_table,
                    &strategy,
                    do_structure,
                    clear_before_insert,
                    disable_fk,
                    use_tx,
                    target_names,
                    &stream_types,
                    can_like,
                    &src,
                    &src_config.conn_type,
                    &src_table,
                    None,
                    None,
                )
                .await?
                {
                    None => {
                        emit_progress("done", total_est, 0);
                        return Ok(skip_result(total_est));
                    }
                    Some(s) => s,
                };
                let bak_q = setup.bak_q.clone();
                let orig_q = setup.orig_q.clone();
                let created_oid = setup.pg_created_oid;
                let sel = super::strategies::postgres::stream_select_sql(
                    &src,
                    &stream_names,
                    &where_sql,
                    &limit_sql,
                );
                let stream = super::strategies::postgres::stream_rows(&mut src_conn, &sel);
                let result = drive_stream(
                    stream,
                    setup,
                    target_names,
                    &conflict,
                    skip_errors,
                    use_tx,
                    disable_fk,
                    batch_usize,
                    total_est,
                    &emit_progress,
                    start,
                )
                .await;
                return super::strategies::postgres::recover_stream_result(
                    result,
                    &dst_config,
                    dst_pwd.as_deref(),
                    bak_q,
                    orig_q,
                    &dst_table,
                    created_oid,
                )
                .await;
            }
            super::MigrationDbStrategy::Sqlite => {
                let source = super::strategies::sqlite::open_stream_source(
                    &src_config,
                    &src_schema,
                    &src_table,
                )
                .await?;
                let mut src_conn = source.conn;
                let src = source.source_ref;
                let col_names = source.column_names;
                let col_types = source.column_types;
                let (stream_names, stream_types) = super::select_migration_stream_columns(
                    &col_names,
                    &col_types,
                    sel_cols.as_deref(),
                )?;
                let target_names = map_dst_cols.as_deref().unwrap_or(&stream_names);
                let total_est = 0u64; // SQLite 无瞬时行数估算
                let can_like = matches!(dst_config.conn_type, ConnType::Sqlite) && src_id == dst_id;
                let setup = match open_stream_dst(
                    &dst_config,
                    dst_pwd.as_deref(),
                    &dst_schema,
                    &dst_table,
                    &strategy,
                    do_structure,
                    clear_before_insert,
                    disable_fk,
                    use_tx,
                    target_names,
                    &stream_types,
                    can_like,
                    &src,
                    &src_config.conn_type,
                    &src_table,
                    None,
                    None,
                )
                .await?
                {
                    None => {
                        emit_progress("done", total_est, 0);
                        return Ok(skip_result(total_est));
                    }
                    Some(s) => s,
                };
                let bak_q = setup.bak_q.clone();
                let orig_q = setup.orig_q.clone();
                let sel = super::strategies::sqlite::stream_select_sql(
                    &src,
                    &stream_names,
                    &where_sql,
                    &limit_sql,
                );
                let stream = super::strategies::sqlite::stream_rows(&mut src_conn, &sel);
                let result = drive_stream(
                    stream,
                    setup,
                    target_names,
                    &conflict,
                    skip_errors,
                    use_tx,
                    disable_fk,
                    batch_usize,
                    total_est,
                    &emit_progress,
                    start,
                )
                .await;
                return super::strategies::sqlite::recover_stream_result(
                    result,
                    &dst_config,
                    bak_q,
                    orig_q,
                    &dst_table,
                )
                .await;
            }
            _ => {}
        }
    }

    // ── 1. 读取源数据 ──────────────────────────────────────────────────────────
    emit_progress("reading", 0, 0);

    // Structure-only copies need metadata and DDL, not a scan of every source row.
    let source_where_sql = super::migration_source_where_sql(&where_sql, do_data);

    if super::migration_shadow_stream_pair_eligible(
        &src_config.conn_type,
        &dst_config.conn_type,
        &strategy,
        do_data,
        same_connection_or_sqlite_file(&src_id, &dst_id, &src_config, &dst_config),
    ) {
        return stream_shadow_migration(
            &src_config,
            src_pwd.as_deref(),
            &src_id,
            &src_schema,
            &src_table,
            &dst_config,
            dst_pwd.as_deref(),
            &dst_id,
            &dst_schema,
            &dst_table,
            sel_cols.as_deref(),
            map_dst_cols.as_deref(),
            &source_where_sql,
            &limit_sql,
            do_structure,
            disable_fk,
            batch as usize,
            start,
            &emit_progress,
        )
        .await;
    }

    let mut col_types: Vec<String> = vec![];
    let mut source_mysql_ddl: Option<String> = None;
    let mut source_duckdb_ddl: Option<String> = None;
    let mut meta_names: Vec<String> = vec![]; // 元数据列名（结果集为空时回退用）
    let (rows_cols, all_rows): (Vec<String>, Vec<Vec<Option<String>>>) =
        match super::migration_source_strategy(&src_config.conn_type) {
            super::MigrationDbStrategy::Mysql
            | super::MigrationDbStrategy::MariaDb
            | super::MigrationDbStrategy::TiDb
            | super::MigrationDbStrategy::OceanBase => {
                // 只有同家族 MySQL 目标需要原始 DDL；跨引擎映射保留既有逻辑。
                let (cols, data, names, types, ddl) =
                    super::strategies::mysql::read_buffered_source(
                        &src_config,
                        src_pwd.as_deref(),
                        &src_schema,
                        &src_table,
                        sel_cols.as_deref(),
                        &source_where_sql,
                        &limit_sql,
                        (do_structure || strategy == "shadow" || strategy == "mirror")
                            && matches!(
                                dst_config.conn_type,
                                ConnType::Mysql
                                    | ConnType::Mariadb
                                    | ConnType::Tidb
                                    | ConnType::OceanBase
                            ),
                    )
                    .await?;
                meta_names = names;
                col_types = types;
                source_mysql_ddl = ddl;
                (cols, data)
            }
            super::MigrationDbStrategy::Postgres
            | super::MigrationDbStrategy::KingBase
            | super::MigrationDbStrategy::OpenGauss => {
                let (cols, data, names, types) = super::strategies::postgres::read_buffered_source(
                    &src_config,
                    src_pwd.as_deref(),
                    &src_schema,
                    &src_table,
                    sel_cols.as_deref(),
                    &source_where_sql,
                    &limit_sql,
                )
                .await?;
                meta_names = names;
                col_types = types;
                (cols, data)
            }
            super::MigrationDbStrategy::Sqlite => {
                let (cols, data, names, types) = super::strategies::sqlite::read_buffered_source(
                    &src_config,
                    &src_schema,
                    &src_table,
                    sel_cols.as_deref(),
                    &source_where_sql,
                    &limit_sql,
                )
                .await?;
                meta_names = names;
                col_types = types;
                (cols, data)
            }
            super::MigrationDbStrategy::Duckdb => {
                let (result, ddl) = super::strategies::duckdb::read_buffered_source(
                    &src_id,
                    &src_config,
                    &src_schema,
                    &src_table,
                    sel_cols.as_deref(),
                    &source_where_sql,
                    row_limit,
                    do_structure && dst_config.conn_type == ConnType::Duckdb,
                    &duck_pool,
                    &registry,
                )
                .await?;
                source_duckdb_ddl = ddl;
                (result.columns, result.rows)
            }
            super::MigrationDbStrategy::Oracle => {
                let (columns, rows, names, types) =
                    super::strategies::oracle::read_buffered_source(
                        &src_id,
                        &src_config,
                        src_pwd.as_deref(),
                        &src_schema,
                        &src_table,
                        sel_cols.as_deref(),
                        &source_where_sql,
                        row_limit,
                        &ss_pool,
                        &registry,
                    )
                    .await?;
                meta_names = names;
                col_types = types;
                (columns, rows)
            }
            super::MigrationDbStrategy::SqlServer => {
                let (columns, rows, names, types) =
                    super::strategies::sqlserver::read_buffered_source(
                        &src_id,
                        &src_config,
                        src_pwd.as_deref(),
                        &src_schema,
                        &src_table,
                        sel_cols.as_deref(),
                        &source_where_sql,
                        row_limit,
                        &ss_pool,
                        &registry,
                    )
                    .await?;
                meta_names = names;
                col_types = types;
                (columns, rows)
            }
            super::MigrationDbStrategy::ClickHouse => {
                let (columns, rows, names, types) =
                    super::strategies::clickhouse::read_buffered_source(
                        &src_id,
                        &src_config,
                        src_pwd.as_deref(),
                        &src_schema,
                        &src_table,
                        sel_cols.as_deref(),
                        &source_where_sql,
                        row_limit,
                        &ss_pool,
                        &registry,
                    )
                    .await?;
                meta_names = names;
                col_types = types;
                (columns, rows)
            }
            super::MigrationDbStrategy::Unsupported => return Err("源连接类型不支持迁移".into()),
        };

    // 实际源列名（结果集为空时回退到元数据列名）
    let src_cols: Vec<String> = if let Some(sc) = &sel_cols {
        sc.clone()
    } else if !rows_cols.is_empty() {
        rows_cols
    } else {
        meta_names.clone()
    };
    if src_cols.is_empty() {
        return Err("无法确定源表列，迁移中止".into());
    }
    // 写入目标的列名（列映射时取目标列名）
    let col_names: Vec<String> = map_dst_cols.clone().unwrap_or_else(|| src_cols.clone());
    // 列映射时类型对齐失效，建表退化为 TEXT
    if sel_cols.is_some() {
        col_types.clear();
    }

    let total_rows = all_rows.len() as u64;
    emit_progress("migrating", total_rows, 0);

    // 非流式覆盖会先重命名旧表；保留备份直到数据写入完全成功。
    let mut mysql_backup: Option<(String, String)> = None;

    // ── 2. 目标存在性检查 ──────────────────────────────────────────────────────
    let target_exists: bool = match super::migration_target_strategy(&dst_config.conn_type) {
        super::MigrationDbStrategy::Mysql
        | super::MigrationDbStrategy::MariaDb
        | super::MigrationDbStrategy::TiDb
        | super::MigrationDbStrategy::OceanBase => {
            super::strategies::mysql::target_table_exists(
                &dst_config,
                dst_pwd.as_deref(),
                &dst_schema,
                &dst_table,
            )
            .await?
        }
        super::MigrationDbStrategy::Postgres
        | super::MigrationDbStrategy::KingBase
        | super::MigrationDbStrategy::OpenGauss => {
            super::strategies::postgres::target_table_exists(
                &dst_config,
                dst_pwd.as_deref(),
                &dst_schema,
                &dst_table,
            )
            .await?
        }
        super::MigrationDbStrategy::Sqlite => {
            super::strategies::sqlite::target_table_exists(&dst_config, &dst_table).await?
        }
        super::MigrationDbStrategy::Duckdb => {
            super::strategies::duckdb::target_table_exists(
                &dst_id,
                &dst_config,
                &dst_table,
                &duck_pool,
                &registry,
            )
            .await
        }
        super::MigrationDbStrategy::Oracle => {
            super::strategies::oracle::target_table_exists(
                &dst_config,
                dst_pwd.as_deref(),
                &dst_schema,
                &dst_table,
                &registry,
            )
            .await?
        }
        super::MigrationDbStrategy::SqlServer => {
            super::strategies::sqlserver::target_table_exists(
                &dst_id,
                &dst_config,
                &dst_schema,
                &dst_table,
                &ss_pool,
            )
            .await?
        }
        super::MigrationDbStrategy::ClickHouse => {
            super::strategies::clickhouse::target_table_exists(
                &dst_config,
                dst_pwd.as_deref(),
                &dst_schema,
                &dst_table,
            )
            .await?
        }
        super::MigrationDbStrategy::Unsupported => return Err("目标连接类型不支持迁移".into()),
    };

    // 跳过策略：目标已存在 → 整表跳过
    if strategy == "skip" && target_exists {
        emit_progress("done", total_rows, 0);
        return Ok(MigrateResult {
            total_rows,
            migrated_rows: 0,
            skipped_rows: total_rows,
            failed_rows: 0,
            elapsed_ms: start.elapsed().as_millis() as u64,
            errors: vec![],
        });
    }
    if (strategy == "truncate" || (strategy == "append" && !do_structure)) && !target_exists {
        return Err(format!(
            "目标表不存在，{}策略要求目标表已存在",
            if strategy == "truncate" {
                "截断"
            } else {
                "追加"
            }
        ));
    }

    // ── 镜像同步 / 原子替换（影子表）：MySQL / PostgreSQL / SQLite ──────────────────
    if strategy == "mirror" || strategy == "shadow" {
        if !do_data {
            return Err(
                "「镜像同步 / 原子替换」需要写入数据，请将迁移内容设为「结构 + 数据」或「仅数据」"
                    .into(),
            );
        }

        // —— PostgreSQL（同库用 LIKE INCLUDING ALL 保留完整结构，跨库退化为 TEXT 列）——
        if matches!(
            dst_config.conn_type,
            ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss
        ) {
            return super::strategies::postgres::migrate_mirror_shadow(
                &src_id,
                &src_schema,
                &src_table,
                &dst_config,
                dst_pwd.as_deref(),
                &dst_id,
                &dst_schema,
                &dst_table,
                &strategy,
                target_exists,
                sel_cols.as_deref(),
                &col_names,
                &col_types,
                &all_rows,
                batch as usize,
                total_rows,
                &emit_progress,
                start,
            )
            .await;
        }
        // —— SQLite（同库用 AS SELECT 复制列与亲和类型；注意 SQLite 无 LIKE，主键/索引不会复制到影子表）——
        if matches!(dst_config.conn_type, ConnType::Sqlite) {
            return super::strategies::sqlite::migrate_mirror_shadow(
                &src_config,
                &src_id,
                &src_schema,
                &src_table,
                &dst_config,
                dst_pwd.as_deref(),
                &dst_id,
                &dst_schema,
                &dst_table,
                &strategy,
                target_exists,
                sel_cols.as_deref(),
                &col_names,
                &col_types,
                &all_rows,
                batch as usize,
                total_rows,
                &emit_progress,
                start,
            )
            .await;
        }
        // —— MySQL 系 ——
        if !matches!(
            dst_config.conn_type,
            ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
        ) {
            return Err("「镜像同步 / 原子替换」仅支持 MySQL / PostgreSQL / SQLite 目标库".into());
        }
        return super::strategies::mysql::migrate_mirror_shadow(
            &dst_config,
            dst_pwd.as_deref(),
            &src_config,
            &dst_schema,
            &dst_table,
            &src_table,
            &strategy,
            target_exists,
            &col_names,
            &col_types,
            &all_rows,
            batch as usize,
            source_mysql_ddl.as_deref(),
            disable_fk,
            total_rows,
            start,
            &emit_progress,
        )
        .await;
    }

    // ── 3. 结构准备（DDL，非事务）────────────────────────────────────────────
    if do_structure && (strategy == "replace" || (strategy == "skip" && !target_exists)) {
        let backup_first = strategy == "replace" && target_exists;
        // 时间戳后缀防止并发任务备份表名冲突
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        match dst_config.conn_type {
            ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
                mysql_backup = super::strategies::mysql::create_target_structure(
                    &dst_config,
                    dst_pwd.as_deref(),
                    &dst_schema,
                    &dst_table,
                    &src_table,
                    matches!(
                        src_config.conn_type,
                        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
                    ),
                    source_mysql_ddl.as_deref(),
                    &col_names,
                    &col_types,
                    backup_first,
                    do_data,
                    ts,
                )
                .await?;
            }
            ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => {
                super::strategies::postgres::create_target_structure(
                    &dst_config,
                    dst_pwd.as_deref(),
                    &dst_schema,
                    &dst_table,
                    backup_first,
                    ts,
                    &col_names,
                    &col_types,
                )
                .await?;
            }
            ConnType::Sqlite => {
                super::strategies::sqlite::create_target_structure(
                    &dst_config,
                    &dst_table,
                    backup_first,
                    ts,
                    &col_names,
                    &col_types,
                    &src_config.conn_type,
                )
                .await?;
            }
            ConnType::Duckdb => {
                super::strategies::duckdb::create_target_structure(
                    &dst_id,
                    &dst_config,
                    &dst_table,
                    &dst_schema,
                    backup_first,
                    ts,
                    source_duckdb_ddl.as_deref(),
                    &src_schema,
                    &src_table,
                    &col_names,
                    &col_types,
                    &duck_pool,
                    &registry,
                )
                .await?;
            }
            _ => return Err("目标连接类型不支持迁移".into()),
        }
    }

    // 仅结构：到此结束，不写数据
    if !do_data {
        emit_progress("done", total_rows, 0);
        return Ok(MigrateResult {
            total_rows: 0,
            migrated_rows: 0,
            skipped_rows: 0,
            failed_rows: 0,
            elapsed_ms: start.elapsed().as_millis() as u64,
            errors: vec![],
        });
    }

    // ── 4. 写入数据（可选事务 / 外键禁用 / 冲突处理 / 容错）──────────────────────
    let mut migrated_rows: u64 = 0;
    let mut failed_rows: u64 = 0;
    let mut errors: Vec<String> = vec![];
    let skip_errors = error_mode == "skip";

    let write_result: Result<(), String> = async {
        match dst_config.conn_type {
            ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase => {
                let (migrated, failed, write_errors) =
                    super::strategies::mysql::write_buffered_target(
                        &dst_config,
                        dst_pwd.as_deref(),
                        &dst_schema,
                        &dst_table,
                        &col_names,
                        &all_rows,
                        batch as usize,
                        &conflict,
                        use_tx,
                        disable_fk,
                        clear_before_insert,
                        skip_errors,
                        total_rows,
                        &emit_progress,
                    )
                    .await?;
                migrated_rows = migrated;
                failed_rows = failed;
                errors.extend(write_errors);
            }
            ConnType::Postgres | ConnType::KingBase | ConnType::OpenGauss => {
                let (migrated, failed, write_errors) =
                    super::strategies::postgres::write_buffered_target(
                        &dst_config,
                        dst_pwd.as_deref(),
                        &dst_schema,
                        &dst_table,
                        &col_names,
                        &all_rows,
                        batch as usize,
                        &conflict,
                        use_tx,
                        clear_before_insert,
                        skip_errors,
                        total_rows,
                        &emit_progress,
                    )
                    .await?;
                migrated_rows = migrated;
                failed_rows = failed;
                errors.extend(write_errors);
            }
            ConnType::Sqlite => {
                let (migrated, failed, write_errors) =
                    super::strategies::sqlite::write_buffered_target(
                        &dst_config,
                        &dst_table,
                        &col_names,
                        &all_rows,
                        batch as usize,
                        &conflict,
                        use_tx,
                        disable_fk,
                        clear_before_insert,
                        skip_errors,
                        total_rows,
                        &emit_progress,
                    )
                    .await?;
                migrated_rows = migrated;
                failed_rows = failed;
                errors.extend(write_errors);
            }
            ConnType::Duckdb => {
                let (migrated, failed, write_errors) =
                    super::strategies::duckdb::write_buffered_target(
                        &dst_id,
                        &dst_config,
                        &dst_table,
                        &col_names,
                        &all_rows,
                        batch as usize,
                        &conflict,
                        use_tx,
                        clear_before_insert,
                        skip_errors,
                        total_rows,
                        &emit_progress,
                        &duck_pool,
                        &registry,
                    )
                    .await?;
                migrated_rows = migrated;
                failed_rows = failed;
                errors.extend(write_errors);
            }
            _ => return Err("目标连接类型不支持迁移".into()),
        }

        Ok(())
    }
    .await;
    if let Some((backup, target)) = mysql_backup {
        super::strategies::mysql::recover_buffered_target(
            &dst_config,
            dst_pwd.as_deref(),
            &backup,
            &target,
            write_result,
            failed_rows,
        )
        .await?;
    } else {
        write_result?;
    }
    emit_progress("done", total_rows, migrated_rows);
    Ok(MigrateResult {
        total_rows,
        migrated_rows,
        skipped_rows: 0,
        failed_rows,
        elapsed_ms: start.elapsed().as_millis() as u64,
        errors,
    })
}

async fn stream_shadow_migration(
    src_config: &ConnConfig,
    src_pwd: Option<&str>,
    src_id: &str,
    src_schema: &str,
    src_table: &str,
    dst_config: &ConnConfig,
    dst_pwd: Option<&str>,
    dst_id: &str,
    dst_schema: &str,
    dst_table: &str,
    selected_columns: Option<&[String]>,
    mapped_target_columns: Option<&[String]>,
    where_sql: &str,
    limit_sql: &str,
    do_structure: bool,
    disable_fk: bool,
    batch: usize,
    start: Instant,
    emit_progress: &(dyn Fn(&str, u64, u64) + Send + Sync),
) -> Result<MigrateResult, String> {
    use crate::models::ConnType;

    if do_structure && selected_columns.is_some() {
        return Err("列映射与原样复制源表结构不兼容；请先创建目标表，再选择「仅数据」迁移".into());
    }

    let target_exists = match super::migration_target_strategy(&dst_config.conn_type) {
        super::MigrationDbStrategy::Mysql
        | super::MigrationDbStrategy::MariaDb
        | super::MigrationDbStrategy::TiDb
        | super::MigrationDbStrategy::OceanBase => {
            super::strategies::mysql::target_table_exists(
                dst_config, dst_pwd, dst_schema, dst_table,
            )
            .await?
        }
        super::MigrationDbStrategy::Postgres
        | super::MigrationDbStrategy::KingBase
        | super::MigrationDbStrategy::OpenGauss => {
            super::strategies::postgres::target_table_exists(
                dst_config, dst_pwd, dst_schema, dst_table,
            )
            .await?
        }
        super::MigrationDbStrategy::Sqlite => {
            super::strategies::sqlite::target_table_exists(dst_config, dst_table).await?
        }
        _ => return Err("影子迁移目标数据库类型不支持流式迁移".into()),
    };

    let mysql_target = matches!(
        dst_config.conn_type,
        ConnType::Mysql | ConnType::Mariadb | ConnType::Tidb | ConnType::OceanBase
    );
    match super::migration_source_strategy(&src_config.conn_type) {
        super::MigrationDbStrategy::Mysql
        | super::MigrationDbStrategy::MariaDb
        | super::MigrationDbStrategy::TiDb
        | super::MigrationDbStrategy::OceanBase => {
            let source = super::strategies::mysql::open_stream_source(
                src_config,
                src_pwd,
                src_schema,
                src_table,
                mysql_target,
                do_structure,
                true,
            )
            .await?;
            let super::strategies::mysql::MysqlStreamSource {
                mut conn,
                guard,
                source_ref,
                column_names,
                column_types,
                total_estimate,
                native_ddl,
                ..
            } = source;
            let _guard = guard;
            let (stream_names, stream_types) = super::select_migration_stream_columns(
                &column_names,
                &column_types,
                selected_columns,
            )?;
            let target_names = mapped_target_columns.unwrap_or(&stream_names);
            let select = super::strategies::mysql::stream_select_sql(
                &source_ref,
                &stream_names,
                &stream_types,
                mysql_target,
                where_sql,
                limit_sql,
            )?;
            let target_types = if selected_columns.is_some() {
                Vec::new()
            } else {
                stream_types.clone()
            };
            let rows = super::strategies::mysql::stream_rows(&mut conn, &select, true);
            super::strategies::mysql::migrate_shadow_stream(
                dst_config,
                dst_pwd,
                dst_schema,
                dst_table,
                target_exists,
                target_names,
                &target_types,
                native_ddl.as_deref(),
                src_table,
                disable_fk,
                batch,
                total_estimate,
                rows,
                start,
                emit_progress,
            )
            .await
        }
        super::MigrationDbStrategy::Postgres
        | super::MigrationDbStrategy::KingBase
        | super::MigrationDbStrategy::OpenGauss => {
            let source = super::strategies::postgres::open_stream_source(
                src_config, src_pwd, src_schema, src_table,
            )
            .await?;
            let super::strategies::postgres::PgStreamSource {
                mut conn,
                guard,
                source_ref,
                column_names,
                column_types,
                total_estimate,
            } = source;
            let _guard = guard;
            let (stream_names, stream_types) = super::select_migration_stream_columns(
                &column_names,
                &column_types,
                selected_columns,
            )?;
            let target_names = mapped_target_columns.unwrap_or(&stream_names);
            let target_types = if selected_columns.is_some() {
                Vec::new()
            } else {
                stream_types
            };
            let select = super::strategies::postgres::stream_select_sql(
                &source_ref,
                &stream_names,
                where_sql,
                limit_sql,
            );
            let rows = super::strategies::postgres::stream_rows(&mut conn, &select);
            super::strategies::postgres::migrate_shadow_stream(
                src_id,
                src_schema,
                src_table,
                dst_config,
                dst_pwd,
                dst_id,
                dst_schema,
                dst_table,
                target_exists,
                selected_columns,
                target_names,
                &target_types,
                batch,
                total_estimate,
                rows,
                emit_progress,
                start,
            )
            .await
        }
        super::MigrationDbStrategy::Sqlite => {
            let source =
                super::strategies::sqlite::open_stream_source(src_config, src_schema, src_table)
                    .await?;
            let super::strategies::sqlite::SqliteStreamSource {
                mut conn,
                source_ref,
                column_names,
                column_types,
            } = source;
            let (stream_names, stream_types) = super::select_migration_stream_columns(
                &column_names,
                &column_types,
                selected_columns,
            )?;
            let target_names = mapped_target_columns.unwrap_or(&stream_names);
            let target_types = if selected_columns.is_some() {
                Vec::new()
            } else {
                stream_types
            };
            let select = super::strategies::sqlite::stream_select_sql(
                &source_ref,
                &stream_names,
                where_sql,
                limit_sql,
            );
            let rows = super::strategies::sqlite::stream_rows(&mut conn, &select);
            super::strategies::sqlite::migrate_shadow_stream(
                src_config,
                src_id,
                src_schema,
                src_table,
                dst_config,
                dst_id,
                dst_table,
                target_exists,
                selected_columns,
                target_names,
                &target_types,
                batch,
                0,
                rows,
                emit_progress,
                start,
            )
            .await
        }
        _ => Err("影子迁移源数据库类型不支持流式迁移".into()),
    }
}

fn same_connection_or_sqlite_file(
    source_id: &str,
    target_id: &str,
    source: &ConnConfig,
    target: &ConnConfig,
) -> bool {
    use crate::models::ConnType;

    if source_id == target_id {
        return true;
    }
    if !matches!(source.conn_type, ConnType::Sqlite)
        || !matches!(target.conn_type, ConnType::Sqlite)
    {
        return false;
    }
    let Some(source_path) = source.file_path.as_deref() else {
        return false;
    };
    let Some(target_path) = target.file_path.as_deref() else {
        return false;
    };
    std::fs::canonicalize(source_path)
        .ok()
        .zip(std::fs::canonicalize(target_path).ok())
        .is_some_and(|(source_path, target_path)| source_path == target_path)
}
