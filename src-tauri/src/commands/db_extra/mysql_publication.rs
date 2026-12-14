use super::{
    mysql_migration_scalar, mysql_numeric_columns_for_target, mysql_qualified, mysql_transfer_row,
    q_mysql, tag_sql, TransferDigest,
};

pub(super) struct MySqlPublication {
    pub(super) final_q: String,
    pub(super) final_name: String,
    pub(super) stage_name: String,
    pub(super) backup_q: Option<String>,
    pub(super) expected_ddl: String,
    pub(super) original_ddl: Option<String>,
    pub(super) schema: String,
    pub(super) content: Option<(Vec<String>, TransferDigest)>,
    pub(super) expected_rows: Option<u64>,
    pub(super) raw_content: Option<(Vec<String>, TransferDigest)>,
}

fn staged_verification_error(stage: &str, error: &str) -> String {
    format!("{error}；正式目标未替换，请核查暂存表 {stage}")
}

pub(super) fn mysql_apply_ddl(raw: &str, src_table: &str, dst_q: &str) -> Result<String, String> {
    let prefix = format!("CREATE TABLE {} (", q_mysql(src_table));
    let rest = raw.strip_prefix(&prefix).ok_or_else(|| {
        "源端 SHOW CREATE TABLE 返回的表名或格式与预期不一致，已中止迁移".to_string()
    })?;
    if !rest.contains("\n)") {
        return Err("源端 SHOW CREATE TABLE 返回不完整，已中止迁移".into());
    }
    Ok(format!("CREATE TABLE {dst_q} ({rest}"))
}

pub(super) async fn create_mysql_verified(
    conn: &mut sqlx::mysql::MySqlConnection,
    ddl: &str,
    dst_q: &str,
    dst_table: &str,
) -> Result<(), String> {
    use sqlx::Row;
    sqlx::query(&tag_sql(ddl))
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("按源表原文建表失败（不会自动改写定义）: {e}"))?;
    let verification = async {
        let row = sqlx::query(&format!("SHOW CREATE TABLE {dst_q}"))
            .fetch_one(&mut *conn)
            .await
            .map_err(|e| format!("读取目标结构校验失败: {e}"))?;
        let actual: String = row
            .try_get(1)
            .map_err(|e| format!("解析目标结构校验失败: {e}"))?;
        let normalized = mysql_apply_ddl(&actual, dst_table, dst_q)?;
        if normalized != ddl {
            return Err("目标数据库生成的结构与源表不一致，已拒绝继续迁移".to_string());
        }
        Ok(())
    }
    .await;
    if let Err(error) = verification {
        sqlx::query(&format!("DROP TABLE {dst_q}"))
            .execute(&mut *conn)
            .await
            .map_err(|e| format!("{error}；清理新建目标表失败: {e}"))?;
        return Err(error);
    }
    Ok(())
}

pub(super) async fn mysql_verify_content(
    conn: &mut sqlx::mysql::MySqlConnection,
    target: &str,
    columns: &[String],
    expected: &TransferDigest,
) -> Result<(), String> {
    use futures::TryStreamExt;
    let mysql_numeric_columns = mysql_numeric_columns_for_target(conn, target, columns).await?;
    let names = if columns.is_empty() {
        "1".into()
    } else {
        columns
            .iter()
            .map(|c| mysql_migration_scalar(q_mysql(c).as_str(), mysql_numeric_columns.contains(c)))
            .collect::<Vec<_>>()
            .join(",")
    };
    let sql = format!("SELECT {names} FROM {target}");
    let mut rows = sqlx::query(&sql).fetch(conn);
    let mut actual = TransferDigest::default();
    while let Some(row) = rows
        .try_next()
        .await
        .map_err(|e| format!("读取暂存数据校验失败: {e}"))?
    {
        actual.add(&mysql_transfer_row(&row).map_err(|e| format!("解析暂存数据校验失败: {e}"))?);
    }
    if actual != *expected {
        return Err("暂存表行数或内容指纹不一致，已拒绝发布目标".into());
    }
    Ok(())
}

/// Hash protocol bytes, not String casts: copies retain BLOB, BIT, float and zero dates.
pub(super) async fn mysql_raw_content_digest(
    conn: &mut sqlx::mysql::MySqlConnection,
    table: &str,
    columns: &[String],
) -> Result<TransferDigest, String> {
    use futures::TryStreamExt;
    use sha2::{Digest, Sha256};
    use sqlx::{Decode, MySql, Row};
    let names = columns
        .iter()
        .map(|c| q_mysql(c))
        .collect::<Vec<_>>()
        .join(",");
    if names.is_empty() {
        return Err("复制内容校验字段不能为空".into());
    }
    let sql = format!("SELECT {names} FROM {table}");
    let mut rows = sqlx::query(&sql).fetch(conn);
    let mut out = TransferDigest::default();
    while let Some(row) = rows
        .try_next()
        .await
        .map_err(|e| format!("读取复制原始内容失败: {e}"))?
    {
        let mut hash = Sha256::new();
        hash.update((row.len() as u64).to_le_bytes());
        for i in 0..row.len() {
            let raw = row
                .try_get_raw(i)
                .map_err(|e| format!("读取复制原始字段失败: {e}"))?;
            // Bypass Option's is_null: SQLx treats binary zero dates as NULL.
            match <&[u8] as Decode<MySql>>::decode(raw) {
                Ok(bytes) => {
                    hash.update([1]);
                    hash.update((bytes.len() as u64).to_le_bytes());
                    hash.update(bytes);
                }
                Err(error) if error.is::<sqlx::error::UnexpectedNullError>() => hash.update([0]),
                Err(error) => return Err(format!("解码复制原始字段失败: {error}")),
            }
        }
        let digest = hash.finalize();
        for (i, bytes) in digest.chunks_exact(8).enumerate() {
            out.sum[i] = out.sum[i].wrapping_add(u64::from_le_bytes(bytes.try_into().unwrap()));
        }
        out.rows += 1;
    }
    Ok(out)
}

pub(super) async fn mysql_read_ddl(
    conn: &mut sqlx::mysql::MySqlConnection,
    table: &str,
) -> Result<String, String> {
    use sqlx::Row;
    sqlx::query(&format!("SHOW CREATE TABLE {table}"))
        .fetch_one(conn)
        .await
        .map_err(|e| format!("读取完整表定义失败: {e}"))?
        .try_get(1)
        .map_err(|e| format!("解析完整表定义失败: {e}"))
}

pub(super) async fn mysql_validate_live_table(
    conn: &mut sqlx::mysql::MySqlConnection,
    schema: &str,
    table: &str,
    require_innodb: bool,
    reject_incoming_fk: bool,
) -> Result<(), String> {
    use sqlx::Row;
    let row = sqlx::query("SELECT CAST(ENGINE AS CHAR CHARACTER SET utf8mb4),CAST(TABLE_TYPE AS CHAR CHARACTER SET utf8mb4) FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?")
        .bind(schema).bind(table).fetch_one(&mut *conn).await.map_err(|e| format!("核验实际表类型失败: {e}"))?;
    let engine: Option<String> = row.try_get(0).map_err(|e| e.to_string())?;
    let kind: String = row.try_get(1).map_err(|e| e.to_string())?;
    if kind != "BASE TABLE" || require_innodb && engine.as_deref() != Some("InnoDB") {
        return Err("实际表不满足普通表/InnoDB 安全条件，已拒绝迁移".into());
    }
    // Copy/migration needs the permissions for its actual SQL, not TRIGGER administration.
    // Hold source MDL and validate visible triggers; invisible triggers cannot be ruled out.
    let qualified = mysql_qualified(schema, table);
    sqlx::query(&format!("SELECT * FROM {qualified} LIMIT 0"))
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("读取表元数据失败: {e}"))?;
    let triggers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE EVENT_OBJECT_SCHEMA=? AND EVENT_OBJECT_TABLE=?")
        .bind(schema).bind(table).fetch_one(&mut *conn).await.map_err(|e| e.to_string())?;
    if triggers > 0 {
        return Err("实际表存在触发器，已拒绝迁移以保护数据".into());
    }
    if reject_incoming_fk {
        let refs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.KEY_COLUMN_USAGE WHERE REFERENCED_TABLE_SCHEMA=? AND REFERENCED_TABLE_NAME=?")
            .bind(schema).bind(table).fetch_one(conn).await.map_err(|e| e.to_string())?;
        if refs > 0 {
            return Err("实际目标表被外键引用，已拒绝覆盖或清空".into());
        }
    }
    Ok(())
}

pub(super) async fn mysql_publish(
    conn: &mut sqlx::mysql::MySqlConnection,
    stage_q: &str,
    publish: &MySqlPublication,
) -> Result<(), String> {
    // Keep publication free of explicit table locks; RENAME TABLE performs the swap atomically.
    let mut publication_started = false;
    let result = async {
        let raw = mysql_read_ddl(conn, stage_q).await?;
        if mysql_apply_ddl(&raw, &publish.stage_name, stage_q)? != publish.expected_ddl {
            return Err(format!("暂存表结构与源定义不一致: {stage_q}"));
        }
        let current_ddl = mysql_read_ddl(conn, stage_q).await?;
        if mysql_apply_ddl(&current_ddl, &publish.stage_name, stage_q)? != publish.expected_ddl {
            return Err(format!("发布前暂存结构校验失败，原目标未替换；暂存表 {stage_q}"));
        }
        mysql_validate_live_table(
            conn,
            &publish.schema,
            &publish.stage_name,
            publish.content.is_some(),
            false,
        )
        .await?;
        if let Some((columns, expected)) = &publish.content {
            mysql_verify_content(conn, stage_q, columns, expected).await?;
        }
        if let Some((columns, expected)) = &publish.raw_content {
            let actual = mysql_raw_content_digest(conn, stage_q, columns).await?;
            if actual != *expected {
                return Err("复制暂存内容发生变化，已拒绝发布正式目标".into());
            }
        }
        if let Some(expected) = publish.expected_rows {
            let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {stage_q}"))
                .fetch_one(&mut *conn)
                .await
                .map_err(|e| e.to_string())?;
            if count < 0 || count as u64 != expected {
                return Err("复制暂存行数发生变化，已拒绝发布".into());
            }
        }
        if let Some(expected) = &publish.original_ddl {
            if mysql_read_ddl(conn, &publish.final_q).await? != *expected {
                return Err(format!("装载期间目标结构发生变化，拒绝覆盖；暂存表 {stage_q}"));
            }
        }
        if publish.backup_q.is_some() {
            mysql_validate_live_table(conn, &publish.schema, &publish.final_name, false, true).await?;
        }
        let rename = match &publish.backup_q {
            Some(backup) => format!(
                "RENAME TABLE {} TO {backup}, {stage_q} TO {}",
                publish.final_q, publish.final_q
            ),
            None => format!("RENAME TABLE {stage_q} TO {}", publish.final_q),
        };
        publication_started = true;
        sqlx::query(&tag_sql(&rename))
            .execute(&mut *conn)
            .await
            .map_err(|e| format!("发布未得到成功确认；请检查目标 {}、暂存 {stage_q}、备份 {:?}，禁止盲目重试或删除: {e}", publish.final_q, publish.backup_q))?;
        let actual = mysql_read_ddl(conn, &publish.final_q).await?;
        if mysql_apply_ddl(&actual, &publish.final_name, stage_q)? != publish.expected_ddl {
            return Err(format!("发布后定义不一致，禁止自动恢复覆盖并保留备份 {:?}；需人工核对 {}", publish.backup_q, publish.final_q));
        }
        Ok(())
    }
    .await;
    match result {
        Err(error) if !publication_started => {
            Err(staged_verification_error(stage_q, &error))
        }
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::staged_verification_error;

    #[test]
    fn staged_verification_failure_reports_recovery_boundary() {
        assert_eq!(
            staged_verification_error("`db`.`__dbterm_stage_123`", "连接被重置"),
            "连接被重置；正式目标未替换，请核查暂存表 `db`.`__dbterm_stage_123`"
        );
    }
}
