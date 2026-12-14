use super::super::super::*;

pub(super) async fn begin_snapshot(conn: &mut sqlx::mysql::MySqlConnection) -> Result<(), String> {
    sqlx::Executor::execute(&mut *conn, "SET time_zone = '+00:00'")
        .await
        .map_err(|e| format!("设置校验时区失败: {e}"))?;
    sqlx::Executor::execute(
        &mut *conn,
        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ",
    )
    .await
    .map_err(|e| format!("设置校验快照隔离级别失败: {e}"))?;
    sqlx::Executor::execute(
        &mut *conn,
        "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY",
    )
    .await
    .map_err(|e| format!("开启只读校验快照失败: {e}"))?;
    Ok(())
}

pub(super) async fn verify_table(
    src_cfg: &ConnConfig,
    src_pwd: Option<&str>,
    src_schema: &str,
    src_table: &str,
    dst_cfg: &ConnConfig,
    dst_pwd: Option<&str>,
    dst_schema: &str,
    dst_table: &str,
) -> Result<VerifyTableResult, String> {
    let (mut source, _source_tunnel) = mysql_connect(src_cfg, src_pwd).await?;
    let (mut target, _target_tunnel) = mysql_connect(dst_cfg, dst_pwd).await?;
    let source_schema = if src_schema.is_empty() {
        sqlx::query_scalar::<_, Option<String>>("SELECT DATABASE()")
            .fetch_one(&mut source)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("源库未选择数据库")?
    } else {
        src_schema.into()
    };
    let target_schema = if dst_schema.is_empty() {
        sqlx::query_scalar::<_, Option<String>>("SELECT DATABASE()")
            .fetch_one(&mut target)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("目标库未选择数据库")?
    } else {
        dst_schema.into()
    };
    for conn in [&mut source, &mut target] {
        begin_snapshot(conn).await?;
    }
    let result: Result<VerifyTableResult, String> = async {
        async fn snapshot_table(
            conn: &mut sqlx::mysql::MySqlConnection,
            schema: &str,
            table: &str,
        ) -> Result<(String, Vec<String>), String> {
            let qualified = mysql_qualified(schema, table);
            sqlx::Executor::execute(
                &mut *conn,
                format!("SELECT * FROM {qualified} LIMIT 0").as_str(),
            )
            .await
            .map_err(|e| format!("获取校验元数据锁失败: {e}"))?;
            let (engine, kind): (Option<String>, String) = sqlx::query_as(
                "SELECT CAST(ENGINE AS CHAR),CAST(TABLE_TYPE AS CHAR) FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?",
            )
            .bind(schema)
            .bind(table)
            .fetch_one(&mut *conn)
            .await
            .map_err(|e| format!("读取校验表类型失败: {e}"))?;
            if kind != "BASE TABLE"
                || !engine
                    .as_deref()
                    .is_some_and(|engine| engine.eq_ignore_ascii_case("InnoDB"))
            {
                return Err(
                    "完整内容校验仅支持 InnoDB 普通表，其他引擎无法保证一致性快照".into(),
                );
            }
            let columns: Vec<String> = sqlx::query_scalar(
                "SELECT CAST(COLUMN_NAME AS CHAR CHARACTER SET utf8mb4) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? ORDER BY ORDINAL_POSITION",
            )
            .bind(schema)
            .bind(table)
            .fetch_all(&mut *conn)
            .await
            .map_err(|e| format!("读取完整校验字段失败: {e}"))?;
            if columns.is_empty() {
                return Err("完整校验字段为空，已拒绝给出一致结论".into());
            }
            Ok((mysql_read_ddl(conn, &qualified).await?, columns))
        }

        let (source_ddl, source_columns) =
            snapshot_table(&mut source, &source_schema, src_table).await?;
        let (target_ddl, target_columns) =
            snapshot_table(&mut target, &target_schema, dst_table).await?;
        let structure_match = mysql_apply_ddl(&source_ddl, src_table, "`__DBTERM_VERIFY__`")?
            == mysql_apply_ddl(&target_ddl, dst_table, "`__DBTERM_VERIFY__`")?;
        let source_digest = mysql_raw_content_digest(
            &mut source,
            &mysql_qualified(&source_schema, src_table),
            &source_columns,
        )
        .await?;
        let target_digest = mysql_raw_content_digest(
            &mut target,
            &mysql_qualified(&target_schema, dst_table),
            &target_columns,
        )
        .await?;
        let src_count =
            i64::try_from(source_digest.rows).map_err(|_| "源表行数超出显示范围")?;
        let dst_count =
            i64::try_from(target_digest.rows).map_err(|_| "目标表行数超出显示范围")?;
        Ok(VerifyTableResult {
            table: src_table.into(),
            src_count,
            dst_count,
            count_match: src_count == dst_count,
            content_checked: Some(true),
            content_match: Some(source_columns == target_columns && source_digest == target_digest),
            structure_match: Some(structure_match),
            snapshot_boundary: Some("逐表校验双方各自的只读一致性快照；不共享跨库或迁移时点快照，也不代表整库同一时点。全量逐行读取生成指纹，非逐字节证明。".into()),
            error: None,
        })
    }
    .await;
    let source_rollback = sqlx::Executor::execute(&mut source, "ROLLBACK").await;
    let target_rollback = sqlx::Executor::execute(&mut target, "ROLLBACK").await;
    if let Err(error) = source_rollback {
        return Err(format!("结束源校验快照失败: {error}"));
    }
    if let Err(error) = target_rollback {
        return Err(format!("结束目标校验快照失败: {error}"));
    }
    result
}
