use super::*;

pub(super) async fn finish_single_row_update<S>(
    session: &mut S,
    result: Result<u64, String>,
    mut execute: impl for<'a> FnMut(
        &'a mut S,
        &'a str,
    ) -> futures::future::BoxFuture<'a, Result<u64, String>>,
) -> Result<(), String> {
    let checked = result.and_then(|count| {
        if count == 1 {
            Ok(())
        } else {
            Err(format!("预期影响 1 行，实际影响 {count} 行"))
        }
    });
    if let Err(error) = checked {
        return match execute(session, "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION").await {
            Ok(_) => Err(format!("{error}；已回滚")),
            Err(rollback) => Err(format!("{error}；回滚失败，事务结果未知: {rollback}")),
        };
    }
    execute(session, "COMMIT TRANSACTION")
        .await
        .map(|_| ())
        .map_err(|e| format!("提交失败，提交结果未知；请核实数据库状态，勿重复提交: {e}"))
}

fn execute_locked_update_control<'a>(
    entry: &'a mut SsEntry,
    sql: &'a str,
) -> futures::future::BoxFuture<'a, Result<u64, String>> {
    Box::pin(async move {
        query_on_locked_entry(entry, sql)
            .await
            .map(|r| r.rows_affected)
    })
}

pub async fn ss_update_cell(
    id: &str,
    config: &ConnConfig,
    schema: &str,
    table: &str,
    column: &str,
    new_value: Option<String>,
    pk_columns: &[String],
    pk_values: &[Option<String>],
    expected_value: &Option<String>,
    _pool: &SsPool,
    ss_schema: Option<&str>,
) -> Result<(), String> {
    require_write(config)?;
    crate::commands::db_extra::validate_native_insert_rows(pk_columns, &[pk_values.to_vec()])?;
    let dedicated: SsPool = Arc::new(Mutex::new(HashMap::new()));
    let effective = table_write_config(config, schema);
    let entry_arc = get_entry(
        id,
        &dedicated,
        &effective,
        crate::keychain::get_password(id)?.as_deref(),
    )
    .await?;
    let mut entry = entry_arc.lock().await;
    let target = resolve_table_target_in_schema(&mut entry, table, ss_schema).await?;

    query_on_locked_entry(&mut entry, "SET XACT_ABORT ON; BEGIN TRANSACTION")
        .await
        .map_err(|e| format!("开启更新事务失败: {e}"))?;
    query_on_locked_entry(
        &mut entry,
        &format!("SELECT TOP 1 1 FROM {target} WITH (TABLOCKX,HOLDLOCK)"),
    )
    .await?;
    for checked in std::iter::once(column).chain(pk_columns.iter().map(String::as_str)) {
        let type_sql=format!("SELECT TYPE_NAME(c.system_type_id) AS kind FROM sys.columns c WHERE c.object_id=OBJECT_ID(N'{}') AND c.name=N'{}'",target.replace('\'',"''"),checked.replace('\'',"''"));
        let kinds = query_on_locked_entry(&mut entry, &type_sql).await?;
        if !kinds
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(|v| v.as_deref())
            .is_some_and(|kind| {
                matches!(
                    kind,
                    "varchar"
                        | "nvarchar"
                        | "char"
                        | "nchar"
                        | "tinyint"
                        | "smallint"
                        | "int"
                        | "bigint"
                        | "decimal"
                        | "numeric"
                )
            })
        {
            return Err("字段或定位键尚不能恢复精确并发基线，请使用显式 SQL".into());
        }
    }

    // T-SQL 标识符引用：[name]，内部 ] 转义为 ]]
    let q_br = |s: &str| format!("[{}]", s.replace(']', "]]"));

    // 顺序分配参数位 @P1, @P2, ...
    let mut next_p: usize = 1;
    let set_part = if new_value.is_some() {
        let r = format!("{} = @P{next_p}", q_br(column));
        next_p += 1;
        r
    } else {
        format!("{} = NULL", q_br(column))
    };

    let mut where_parts: Vec<String> = Vec::with_capacity(pk_columns.len());
    for (c, v) in pk_columns.iter().zip(pk_values.iter()) {
        if v.is_some() {
            where_parts.push(format!("CONVERT(varbinary(max),CONVERT(nvarchar(max),{})) = CONVERT(varbinary(max),CAST(@P{next_p} AS nvarchar(max)))", q_br(c)));
            next_p += 1;
        } else {
            where_parts.push(format!("{} IS NULL", q_br(c)));
        }
    }

    where_parts.push(if expected_value.is_some() { format!("CONVERT(varbinary(max),CONVERT(nvarchar(max),{})) = CONVERT(varbinary(max),CAST(@P{next_p} AS nvarchar(max)))",q_br(column)) } else { format!("{} IS NULL",q_br(column)) });
    let sql = format!(
        "UPDATE {target} SET {set_part} WHERE {}",
        where_parts.join(" AND ")
    );

    let mut query = tiberius::Query::new(sql);
    if let Some(ref val) = new_value {
        query.bind(val.as_str());
    }
    for v in pk_values {
        if let Some(ref pv) = v {
            query.bind(pv.as_str());
        }
    }

    if let Some(value) = expected_value {
        query.bind(value.as_str());
    }
    let result = query
        .execute(&mut entry.client)
        .await
        .map(|r| r.total())
        .map_err(|e| format!("更新失败: {e}"));
    finish_single_row_update(&mut *entry, result, execute_locked_update_control).await
}
