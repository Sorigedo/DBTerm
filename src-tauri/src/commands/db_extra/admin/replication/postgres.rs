use super::super::super::*;

pub(super) async fn replication_status(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<ReplicationStatus, String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let is_standby: bool = sqlx::query("SELECT pg_is_in_recovery()")
        .fetch_one(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?
        .try_get::<bool, _>(0)
        .unwrap_or(false);
    if !is_standby {
        return Ok(ReplicationStatus {
            is_replica: false,
            ..Default::default()
        });
    }
    let row = sqlx::query(
        "SELECT sent_lsn::text, replay_lsn::text,
                EXTRACT(EPOCH FROM (now() - pg_last_xact_replay_timestamp()))::float8 AS lag_s
         FROM pg_stat_replication LIMIT 1",
    )
    .fetch_optional(&mut conn)
    .await
    .map_err(|error| format!("{error}"))?;
    let (sent_lsn, replay_lsn, lag_seconds) = match row {
        Some(row) => (
            row.try_get::<String, _>(0).unwrap_or_default(),
            row.try_get::<String, _>(1).unwrap_or_default(),
            row.try_get::<Option<f64>, _>(2).ok().flatten(),
        ),
        None => (String::new(), String::new(), None),
    };
    Ok(ReplicationStatus {
        is_replica: true,
        replica_running: true,
        source_host: String::new(),
        source_port: 0,
        replica_io_state: "streaming".into(),
        lag_seconds,
        binlog_file: String::new(),
        binlog_pos: 0,
        error_msg: String::new(),
        sent_lsn,
        replay_lsn,
    })
}

pub(super) async fn list_sequences(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<SequenceInfo>, String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let schema_name = if schema.is_empty() { "public" } else { schema };
    let sql = "SELECT s.sequence_schema, s.sequence_name, \
                pg_sequences.last_value, \
                a.table_name, a.column_name \
         FROM information_schema.sequences s \
         JOIN pg_sequences ON pg_sequences.schemaname = s.sequence_schema \
           AND pg_sequences.sequencename = s.sequence_name \
         LEFT JOIN information_schema.columns a \
           ON a.column_default LIKE '%' || s.sequence_name || '%' \
           AND a.table_schema = s.sequence_schema \
         WHERE s.sequence_schema = $1 \
         ORDER BY s.sequence_name";
    let rows = sqlx::query(sql)
        .bind(schema_name)
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    let mut result = Vec::new();
    for row in rows {
        let seq_name: String = row.try_get(1).unwrap_or_default();
        let last_value: Option<i64> = row.try_get(2).unwrap_or(None);
        let table_name: Option<String> = row.try_get(3).unwrap_or(None);
        let column_name: Option<String> = row.try_get(4).unwrap_or(None);
        result.push(SequenceInfo {
            table_name: table_name.unwrap_or_default(),
            column_name: column_name.unwrap_or_default(),
            current_value: last_value.unwrap_or(1),
            seq_name: Some(seq_name),
        });
    }
    Ok(result)
}

pub(super) async fn set_auto_increment(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    value: i64,
) -> Result<(), String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    validate_ident(table)?;
    let sql = set_auto_increment_sql(schema, table, value);
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    Ok(())
}

pub(super) fn set_auto_increment_sql(schema: &str, table: &str, value: i64) -> String {
    let schema_name = if schema.is_empty() { "public" } else { schema };
    format!(
        "SELECT setval({}.{}, {})",
        q_dq(schema_name),
        q_dq(table),
        value
    )
}

pub(super) async fn list_partitions(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<Vec<PartitionInfo>, String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let schema_name = if schema.is_empty() { "public" } else { schema };
    let sql = "SELECT child.relname, parent.relname, pg_get_expr(c.relpartbound, c.oid) \
               FROM pg_inherits \
               JOIN pg_class parent ON pg_inherits.inhparent = parent.oid \
               JOIN pg_class child  ON pg_inherits.inhrelid  = child.oid \
               JOIN pg_class c      ON c.oid = child.oid \
               JOIN pg_namespace ns ON ns.oid = parent.relnamespace \
               WHERE parent.relname = $1 AND ns.nspname = $2 \
               ORDER BY child.relname";
    let rows = sqlx::query(sql)
        .bind(table)
        .bind(schema_name)
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    let mut result = Vec::new();
    for row in rows {
        let name: String = row.try_get(0).unwrap_or_default();
        let description: String = row.try_get(2).unwrap_or_default();
        let count_sql = format!("SELECT COUNT(*) FROM {}.{}", q_dq(schema_name), q_dq(&name));
        let row_count: i64 = sqlx::query(&count_sql)
            .fetch_one(&mut conn)
            .await
            .ok()
            .map(|row| row.try_get::<i64, _>(0).unwrap_or(0))
            .unwrap_or(0);
        result.push(PartitionInfo {
            name,
            method: "PARTITION".into(),
            expression: String::new(),
            description,
            row_count,
            data_length_mb: 0.0,
            created_time: String::new(),
        });
    }
    Ok(result)
}

pub(super) async fn drop_partition(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    partition_name: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let sql = drop_partition_sql(schema, partition_name);
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    Ok(())
}

pub(super) fn drop_partition_sql(schema: &str, partition_name: &str) -> String {
    let schema_name = if schema.is_empty() { "public" } else { schema };
    format!(
        "DROP TABLE IF EXISTS {}.{}",
        q_dq(schema_name),
        q_dq(partition_name)
    )
}

pub(super) async fn truncate_partition(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    partition_name: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = pg_connect(config, password).await?;
    let sql = truncate_partition_sql(schema, partition_name);
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    Ok(())
}

pub(super) fn truncate_partition_sql(schema: &str, partition_name: &str) -> String {
    let schema_name = if schema.is_empty() { "public" } else { schema };
    format!("TRUNCATE {}.{}", q_dq(schema_name), q_dq(partition_name))
}
