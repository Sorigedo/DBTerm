use super::super::super::{ConnConfig, ImportResult};

pub async fn sqlite_import_rows(
    config: &ConnConfig,
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Option<String>>],
    has_header: bool,
    on_error: &str,
) -> Result<ImportResult, String> {
    if on_error == "stop" {
        return super::import_rows_stop(config, None, schema, table, columns, rows).await;
    }
    let mut inserted = 0;
    let mut skipped = 0;
    let mut errors = Vec::new();
    use crate::commands::query::sqlite_url;
    use sqlx::{sqlite::SqliteConnection, Connection};
    let url = sqlite_url(config)?;
    let mut conn = SqliteConnection::connect(&url)
        .await
        .map_err(|e| format!("SQLite 连接失败: {e}"))?;
    let target = if schema.is_empty() {
        super::super::super::q_dq(table)
    } else {
        format!(
            "{}.{}",
            super::super::super::q_dq(schema),
            super::super::super::q_dq(table)
        )
    };
    let col_list = columns
        .iter()
        .map(|c| super::super::super::q_dq(c))
        .collect::<Vec<_>>()
        .join(", ");
    let row_ph = (0..columns.len())
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(", ");
    let sql = super::super::super::tag_sql(&format!(
        "INSERT INTO {target} ({col_list}) VALUES ({row_ph})"
    ));
    let mut tx = conn
        .begin()
        .await
        .map_err(|e| format!("开启导入事务失败: {e}"))?;
    let outcome: Result<(), String> = async {
        for (line_no, row) in rows.iter().enumerate() {
            sqlx::query("SAVEPOINT dbterm_import_row")
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            let mut q = sqlx::query(&sql);
            for val in row {
                q = q.bind(val.as_deref());
            }
            match q.execute(&mut *tx).await {
                Ok(r) => {
                    sqlx::query("RELEASE SAVEPOINT dbterm_import_row")
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;
                    inserted += r.rows_affected();
                }
                Err(e) => {
                    let skippable = match &e {
                        sqlx::Error::Database(db) => db.code().is_some_and(|c| {
                            matches!(
                                c.as_ref(),
                                "275" | "531" | "787" | "1299" | "1555" | "2067" | "2579" | "3091"
                            )
                        }),
                        _ => false,
                    };
                    if !skippable {
                        return Err(format!("导入发生不可跳过的错误: {e}"));
                    }
                    sqlx::query("ROLLBACK TO SAVEPOINT dbterm_import_row")
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| format!("恢复导入保存点失败: {e}"))?;
                    sqlx::query("RELEASE SAVEPOINT dbterm_import_row")
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;
                    skipped += 1;
                    errors.push(format!(
                        "第 {} 行插入失败: {e}",
                        line_no + 1 + if has_header { 1 } else { 0 }
                    ));
                }
            }
        }
        Ok(())
    }
    .await;
    if let Err(reason) = outcome {
        return match tx.rollback().await {
            Ok(()) => Err(format!("{reason}；本次导入已回滚")),
            Err(e) => Err(format!(
                "{reason}；回滚未确认: {e}；请核查目标，禁止自动重试"
            )),
        };
    }
    tx.commit()
        .await
        .map_err(|e| format!("导入提交未获确认，结果未知，请核对目标，禁止自动重试: {e}"))?;
    Ok(ImportResult {
        inserted,
        skipped,
        errors,
    })
}
