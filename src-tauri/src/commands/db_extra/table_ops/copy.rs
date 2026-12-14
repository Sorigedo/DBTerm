use super::super::mysql_publication::{
    create_mysql_verified, mysql_apply_ddl, mysql_publish, mysql_raw_content_digest,
    mysql_read_ddl, mysql_validate_live_table, MySqlPublication,
};
use super::super::*;

pub async fn copy_table_impl(
    id: String,
    schema: String,
    src_table: String,
    dst_table: String,
    copy_data: bool,
    storage: State<'_, StorageState>,
) -> Result<(), String> {
    validate_ident(&src_table)?;
    validate_ident(&dst_table)?;
    if !schema.is_empty() {
        validate_ident(&schema)?;
    }

    let (config, password) = load_conn(&id, &storage).await?;
    ensure_writable(&config)?;
    let engine = super::engine_for(&config.conn_type);
    if !super::supports(engine, super::TableOperation::Copy) {
        return Err("此连接类型不支持复制表操作".into());
    }
    match engine {
        super::TableEngine::Mysql => {
            mysql_copy_table_atomic(
                &config,
                password.as_deref(),
                &schema,
                &src_table,
                &dst_table,
                copy_data,
                &|_| {},
            )
            .await
        }
        _ => Err("此连接类型不支持复制表操作".into()),
    }
}

pub async fn mysql_copy_table_atomic(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    src_table: &str,
    dst_table: &str,
    copy_data: bool,
    before_publish: &(dyn Fn(&str) + Send + Sync),
) -> Result<(), String> {
    use sqlx::Row;
    if src_table.eq_ignore_ascii_case(dst_table) {
        return Err("源表与目标表同名，已拒绝复制".into());
    }
    let (mut source, _source_tunnel) = mysql_connect(config, password).await?;
    let schema = if schema.is_empty() {
        sqlx::query_scalar::<_, Option<String>>("SELECT DATABASE()")
            .fetch_one(&mut source)
            .await
            .map_err(|e| format!("读取数据库失败: {e}"))?
            .ok_or("必须明确选择数据库")?
    } else {
        schema.to_string()
    };
    let src = mysql_qualified(&schema, src_table);
    let dst = mysql_qualified(&schema, dst_table);
    sqlx::query("SET SESSION lock_wait_timeout=30")
        .execute(&mut source)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("SET time_zone = '+00:00'")
        .execute(&mut source)
        .await
        .map_err(|e| format!("设置复制源时区失败: {e}"))?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut source)
        .await
        .map_err(|e| format!("设置复制源快照隔离级别失败: {e}"))?;
    sqlx::Executor::execute(
        &mut source,
        sqlx::raw_sql("START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY"),
    )
    .await
    .map_err(|e| format!("建立复制源快照失败: {e}"))?;
    // Keep source metadata fixed on a separate connection; target DDL cannot implicitly commit this lock.
    mysql_validate_live_table(&mut source, &schema, src_table, copy_data, false).await?;
    let self_refs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.KEY_COLUMN_USAGE WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND REFERENCED_TABLE_SCHEMA=TABLE_SCHEMA AND REFERENCED_TABLE_NAME=TABLE_NAME")
        .bind(&schema).bind(src_table).fetch_one(&mut source).await.map_err(|e| e.to_string())?;
    if self_refs > 0 {
        return Err("源表含自引用外键，无法保证改名后定义一致，已拒绝复制".into());
    }
    let source_sql_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
        .fetch_one(&mut source)
        .await
        .map_err(|e| format!("读取复制源会话模式失败: {e}"))?;
    let raw = mysql_read_ddl(&mut source, &src).await?;
    let meta = sqlx::query("SELECT CAST(COLUMN_NAME AS CHAR CHARACTER SET utf8mb4),CAST(EXTRA AS CHAR CHARACTER SET utf8mb4) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? ORDER BY ORDINAL_POSITION")
        .bind(&schema).bind(src_table).fetch_all(&mut source).await.map_err(|e| format!("读取完整源字段失败: {e}"))?;
    let mut columns = Vec::new();
    let mut digest_columns = Vec::new();
    for row in meta {
        let name: String = row.try_get(0).map_err(|e| e.to_string())?;
        let extra: String = row.try_get(1).map_err(|e| e.to_string())?;
        digest_columns.push(name.clone());
        if !extra.to_ascii_uppercase().contains("GENERATED")
            || extra.to_ascii_uppercase().contains("DEFAULT_GENERATED")
        {
            columns.push(name);
        }
    }
    if columns.is_empty() {
        return Err("源表无可复制字段，已拒绝复制".into());
    }
    let expected_source = if copy_data {
        mysql_raw_content_digest(&mut source, &src, &digest_columns).await?
    } else {
        TransferDigest::default()
    };
    let (mut target, _target_tunnel) = mysql_connect(config, password).await?;
    let target_sql_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
        .fetch_one(&mut target)
        .await
        .map_err(|e| format!("读取复制目标会话模式失败: {e}"))?;
    validate_schema_sql_modes(&source_sql_mode, &target_sql_mode)?;
    sqlx::query("SET time_zone = '+00:00'")
        .execute(&mut target)
        .await
        .map_err(|e| format!("设置复制目标时区失败: {e}"))?;
    let exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?",
    )
    .bind(&schema)
    .bind(dst_table)
    .fetch_one(&mut target)
    .await
    .map_err(|e| e.to_string())?;
    if exists != 0 {
        return Err("目标表已存在，已拒绝复制，不覆盖已有表".into());
    }
    sqlx::query("SET SESSION lock_wait_timeout=30, SESSION innodb_lock_wait_timeout=30")
        .execute(&mut target)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("SET SESSION FOREIGN_KEY_CHECKS=1")
        .execute(&mut target)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("SET SESSION sql_mode=CONCAT(@@SESSION.sql_mode, ',NO_AUTO_VALUE_ON_ZERO')")
        .execute(&mut target)
        .await
        .map_err(|e| e.to_string())?;
    let stage_name = format!("__dbterm_copy_{}", uuid::Uuid::new_v4().simple());
    let stage = mysql_qualified(&schema, &stage_name);
    let expected_ddl = mysql_apply_ddl(&raw, src_table, &stage)?;
    create_mysql_verified(&mut target, &expected_ddl, &stage, &stage_name).await?;
    let prepared: Result<u64, String> = async {
        sqlx::Executor::execute(&mut target, sqlx::raw_sql("START TRANSACTION"))
            .await
            .map_err(|e| format!("开启复制写事务失败: {e}"))?;
        mysql_validate_live_table(&mut target, &schema, &stage_name, copy_data, false).await?;
        let n = if copy_data {
            let list = columns
                .iter()
                .map(|c| q_mysql(c))
                .collect::<Vec<_>>()
                .join(",");
            let result = sqlx::query(&tag_sql(&format!(
                "INSERT INTO {stage} ({list}) SELECT {list} FROM {src}"
            )))
            .execute(&mut target)
            .await
            .map_err(|e| format!("复制数据失败: {e}"))?;
            let warnings: u64 = sqlx::Executor::fetch_one(&mut target, "SHOW COUNT(*) WARNINGS")
                .await
                .map_err(|e| format!("核验复制警告失败: {e}"))?
                .try_get(0)
                .map_err(|e| e.to_string())?;
            if warnings != 0 {
                return Err("复制产生数据库警告，拒绝提交以防静默转换".into());
            }
            result.rows_affected()
        } else {
            0
        };
        if mysql_apply_ddl(
            &mysql_read_ddl(&mut target, &stage).await?,
            &stage_name,
            &stage,
        )? != expected_ddl
        {
            return Err("复制后的完整 DDL 不一致，已拒绝发布".into());
        }
        let actual = mysql_raw_content_digest(&mut target, &stage, &digest_columns).await?;
        if actual != expected_source {
            return Err("复制内容与源快照不一致（源数据可能在复制期间变化），已拒绝发布".into());
        }
        Ok(n)
    }
    .await;
    let expected_rows = match prepared {
        Ok(n) => n,
        Err(error) => {
            sqlx::Executor::execute(&mut target, sqlx::raw_sql("ROLLBACK"))
                .await
                .map_err(|e| format!("{error}；回滚未确认，暂存表 {stage} 保留供核查: {e}"))?;
            sqlx::query(&format!("DROP TABLE {stage}"))
                .execute(&mut target)
                .await
                .map_err(|e| format!("{error}；暂存表 {stage} 清理失败: {e}"))?;
            return Err(format!("{error}；尚未发布正式目标"));
        }
    };
    let expected_raw = expected_source;
    // A lost COMMIT reply is ambiguous. Never clean up a final table or retry automatically.
    sqlx::Executor::execute(&mut target, sqlx::raw_sql("COMMIT"))
        .await
        .map_err(|e| format!("复制暂存提交未确认，暂存表 {stage} 保留；勿自动重试: {e}"))?;
    before_publish(&stage);
    let publication = MySqlPublication {
        final_q: dst,
        final_name: dst_table.to_string(),
        stage_name,
        backup_q: None,
        expected_ddl,
        original_ddl: None,
        schema,
        content: None,
        expected_rows: Some(expected_rows),
        raw_content: Some((digest_columns, expected_raw)),
    };
    mysql_publish(&mut target, &stage, &publication).await
}
