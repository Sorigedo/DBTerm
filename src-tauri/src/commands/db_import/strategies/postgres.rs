use super::super::super::{ConnConfig, ImportResult};

pub async fn pg_import_rows(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
    has_header: bool,
    on_error: &str,
) -> Result<ImportResult, String> {
    if on_error == "stop" {
        return super::import_rows_stop(config, password, schema, table, columns, rows).await;
    }
    if columns.is_empty() || columns.len() > 65_535 || rows.iter().any(|r| r.len() != columns.len())
    {
        return Err("导入列数无效或记录宽度不一致，未执行写入".into());
    }
    use sqlx::Connection;
    let (mut conn, _t) = super::super::super::pg_connect(config, password).await?;
    let schema = if schema.is_empty() { "public" } else { schema };
    let target = format!(
        "{}.{}",
        super::super::super::q_dq(schema),
        super::super::super::q_dq(table)
    );
    let col_list = columns
        .iter()
        .map(|c| super::super::super::q_dq(c))
        .collect::<Vec<_>>()
        .join(",");
    let mut tx = conn
        .begin()
        .await
        .map_err(|e| format!("开启导入事务失败: {e}"))?;
    let outcome: Result<ImportResult, String> = async {
        let metadata =
            super::super::super::pg_write_types::target_types(&mut *tx, schema, table).await?;
        let types = columns
            .iter()
            .map(|c| {
                metadata
                    .get(c)
                    .cloned()
                    .ok_or_else(|| format!("目标字段不存在: {c}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut result = ImportResult {
            inserted: 0,
            skipped: 0,
            errors: Vec::new(),
        };
        let batch_size = (65_535 / columns.len()).min(200);
        for (batch, chunk) in rows.chunks(batch_size).enumerate() {
            let mut pending = vec![(0usize, chunk)];
            while let Some((relative, part)) = pending.pop() {
                sqlx::query("SAVEPOINT dbterm_import_row")
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                let mut parameter = 0usize;
                let values = part
                    .iter()
                    .map(|_| {
                        let placeholders = (0..columns.len())
                            .map(|column| {
                                parameter += 1;
                                format!(
                                    "CAST({}{}::text AS {})",
                                    char::from(36),
                                    parameter,
                                    types[column]
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(",");
                        format!("({placeholders})")
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = super::super::super::tag_sql(&format!(
                    "INSERT INTO {target} ({col_list}) VALUES {values}"
                ));
                let mut query = sqlx::query(&sql);
                for row in part {
                    for value in row {
                        query = query.bind(value.as_deref());
                    }
                }
                let rejected = match query.execute(&mut *tx).await {
                    Ok(done) => {
                        sqlx::query("RELEASE SAVEPOINT dbterm_import_row")
                            .execute(&mut *tx)
                            .await
                            .map_err(|e| e.to_string())?;
                        result.inserted += done.rows_affected();
                        continue;
                    }
                    Err(e) => {
                        let can_skip = match &e {
                            sqlx::Error::Database(db) => db
                                .code()
                                .is_some_and(|c| c.starts_with("22") || c.starts_with("23")),
                            _ => false,
                        };
                        if !can_skip {
                            return Err(format!("导入发生不可跳过的错误: {e}"));
                        }
                        e.to_string()
                    }
                };
                sqlx::query("ROLLBACK TO SAVEPOINT dbterm_import_row")
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("恢复导入保存点失败: {e}"))?;
                sqlx::query("RELEASE SAVEPOINT dbterm_import_row")
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| e.to_string())?;
                if part.len() > 1 {
                    for i in (0..part.len()).rev() {
                        pending.push((relative + i, &part[i..i + 1]));
                    }
                } else {
                    result.skipped += 1;
                    result.errors.push(format!(
                        "第{}条记录被跳过: {rejected}",
                        batch * batch_size + relative + 1 + usize::from(has_header)
                    ));
                }
            }
        }
        Ok(result)
    }
    .await;
    match outcome {
        Ok(result) => {
            tx.commit().await.map_err(|e| {
                format!("导入提交未获确认，结果未知，请核对目标，禁止自动重试: {e}")
            })?;
            Ok(result)
        }
        Err(reason) => match tx.rollback().await {
            Ok(()) => Err(format!("{reason}；本次导入已回滚")),
            Err(e) => Err(format!(
                "{reason}；回滚未确认: {e}；请核查目标，禁止自动重试"
            )),
        },
    }
}
