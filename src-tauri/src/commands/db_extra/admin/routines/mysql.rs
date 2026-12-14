use super::super::super::*;

pub(super) async fn drop_routine(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    name: &str,
    kind: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let sql = tag_sql(&drop_routine_sql(schema, name, kind));
    use sqlx::Executor;
    (&mut conn)
        .execute(sqlx::raw_sql(&sql))
        .await
        .map_err(|e| format!("删除 {kind} 失败: {e}"))?;
    Ok(())
}

pub(super) fn drop_routine_sql(schema: &str, name: &str, kind: &str) -> String {
    let qualified = if schema.is_empty() {
        q_mysql(name)
    } else {
        format!("{}.{}", q_mysql(schema), q_mysql(name))
    };
    format!("DROP {kind} IF EXISTS {qualified}")
}

pub(super) async fn call_procedure(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    name: &str,
    param_values: &[&str],
) -> Result<serde_json::Value, String> {
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let sql = tag_sql(&call_procedure_sql(schema, name, param_values.len()));
    let mut query = sqlx::query(&sql);
    for value in param_values {
        query = query.bind(value);
    }
    let (_, rows) = crate::commands::query::collect_query_rows(
        query.fetch(&mut conn),
        crate::commands::query::mysql_cell,
    )
    .await?;
    let result: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|row| {
            serde_json::Value::Object(
                row.into_iter()
                    .enumerate()
                    .map(|(index, value)| {
                        (
                            format!("col{index}"),
                            value
                                .map(serde_json::Value::String)
                                .unwrap_or(serde_json::Value::Null),
                        )
                    })
                    .collect(),
            )
        })
        .collect();
    Ok(serde_json::json!({
        "rows": result,
        "message": format!("执行成功，返回 {} 行", result.len())
    }))
}

pub(super) fn call_procedure_sql(schema: &str, name: &str, parameter_count: usize) -> String {
    let qualified = if schema.is_empty() {
        q_mysql(name)
    } else {
        format!("{}.{}", q_mysql(schema), q_mysql(name))
    };
    let placeholders = (0..parameter_count)
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(", ");
    format!("CALL {qualified}({placeholders})")
}
