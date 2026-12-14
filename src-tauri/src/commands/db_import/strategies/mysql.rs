use super::super::super::{ConnConfig, ImportResult};

pub async fn mysql_import_rows(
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
    let (mut conn, _t) = super::super::super::mysql_connect(config, password).await?;
    let target = if schema.is_empty() {
        super::super::super::q_mysql(table)
    } else {
        format!(
            "{}.{}",
            super::super::super::q_mysql(schema),
            super::super::super::q_mysql(table)
        )
    };
    let col_list = columns
        .iter()
        .map(|c| super::super::super::q_mysql(c))
        .collect::<Vec<_>>()
        .join(",");
    let mut tx = conn
        .begin()
        .await
        .map_err(|e| format!("开启导入事务失败: {e}"))?;
    let outcome: Result<ImportResult, String> = async {
        crate::commands::query::mysql_require_atomic_table(&mut *tx, schema, table).await?;
        let mut result = ImportResult {
            inserted: 0,
            skipped: 0,
            errors: Vec::new(),
        };
        let batch_size = (65_535 / columns.len()).min(200);
        for (batch, chunk) in rows.chunks(batch_size).enumerate() {
            let mut pending = vec![(0usize, chunk)];
            while let Some((relative, part)) = pending.pop() {
                sqlx::Executor::execute(&mut *tx, "SAVEPOINT dbterm_import_row")
                    .await
                    .map_err(|e| e.to_string())?;
                let ph = vec!["?"; columns.len()].join(",");
                let values = vec![format!("({ph})"); part.len()].join(",");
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
                        let warning = sqlx::Executor::fetch_optional(&mut *tx, "SHOW WARNINGS")
                            .await
                            .map_err(|e| format!("读取导入警告失败: {e}"))?
                            .is_some();
                        if !warning {
                            sqlx::Executor::execute(
                                &mut *tx,
                                "RELEASE SAVEPOINT dbterm_import_row",
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                            result.inserted += done.rows_affected();
                            continue;
                        }
                        "数据库返回转换警告，该记录未保留".to_string()
                    }
                    Err(e) => {
                        let can_skip = match &e {
                            sqlx::Error::Database(db) => db
                                .try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>()
                                .is_some_and(|e| {
                                    matches!(
                                        e.number(),
                                        1048 | 1062
                                            | 1264
                                            | 1265
                                            | 1292
                                            | 1366
                                            | 1406
                                            | 1451
                                            | 1452
                                            | 3819
                                            | 4025
                                    )
                                }),
                            _ => false,
                        };
                        if !can_skip {
                            return Err(format!("导入发生不可跳过的错误: {e}"));
                        }
                        e.to_string()
                    }
                };
                sqlx::Executor::execute(&mut *tx, "ROLLBACK TO SAVEPOINT dbterm_import_row")
                    .await
                    .map_err(|e| format!("恢复导入保存点失败: {e}"))?;
                sqlx::Executor::execute(&mut *tx, "RELEASE SAVEPOINT dbterm_import_row")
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
