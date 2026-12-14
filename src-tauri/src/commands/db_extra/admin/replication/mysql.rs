use super::super::super::*;

pub(super) async fn replication_status(
    config: &ConnConfig,
    password: Option<&str>,
) -> Result<ReplicationStatus, String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let rows_result = sqlx::query("SHOW REPLICA STATUS")
        .fetch_all(&mut conn)
        .await;
    let rows = match rows_result {
        Ok(rows) => rows,
        Err(_) => sqlx::query("SHOW SLAVE STATUS")
            .fetch_all(&mut conn)
            .await
            .map_err(|error| format!("{error}"))?,
    };
    if rows.is_empty() {
        return Ok(ReplicationStatus {
            is_replica: false,
            ..Default::default()
        });
    }
    let row = &rows[0];
    let get_str = |column: &str| {
        row.try_get::<Option<String>, _>(column)
            .ok()
            .flatten()
            .unwrap_or_default()
    };
    let get_u16 = |column: &str| {
        row.try_get::<Option<u16>, _>(column)
            .ok()
            .flatten()
            .unwrap_or(0)
    };
    let get_u64 = |column: &str| {
        row.try_get::<Option<u64>, _>(column)
            .ok()
            .flatten()
            .unwrap_or(0)
    };
    let io_run = get_str("Replica_IO_Running").to_ascii_uppercase() == "YES"
        || get_str("Slave_IO_Running").to_ascii_uppercase() == "YES";
    let sql_run = get_str("Replica_SQL_Running").to_ascii_uppercase() == "YES"
        || get_str("Slave_SQL_Running").to_ascii_uppercase() == "YES";
    let lag_seconds = row
        .try_get::<Option<f64>, _>("Seconds_Behind_Source")
        .ok()
        .flatten()
        .or_else(|| {
            row.try_get::<Option<f64>, _>("Seconds_Behind_Master")
                .ok()
                .flatten()
        });
    let io_error = get_str("Last_IO_Error");
    let sql_error = get_str("Last_SQL_Error");
    let error_msg = if !io_error.is_empty() {
        io_error
    } else {
        sql_error
    };
    let source_host = get_str("Source_Host").max(get_str("Master_Host"));
    let source_port = if get_u16("Source_Port") > 0 {
        get_u16("Source_Port")
    } else {
        get_u16("Master_Port")
    };
    let binlog_file = get_str("Relay_Source_Log_File").max(get_str("Relay_Master_Log_File"));
    Ok(ReplicationStatus {
        is_replica: true,
        replica_running: io_run && sql_run,
        source_host,
        source_port,
        replica_io_state: get_str("Replica_IO_State").max(get_str("Slave_IO_State")),
        lag_seconds,
        binlog_file,
        binlog_pos: get_u64("Exec_Source_Log_Pos").max(get_u64("Exec_Master_Log_Pos")),
        error_msg,
        sent_lsn: String::new(),
        replay_lsn: String::new(),
    })
}

pub(super) async fn list_sequences(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
) -> Result<Vec<SequenceInfo>, String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let schema_name = if schema.is_empty() {
        config.database.as_deref().unwrap_or("")
    } else {
        schema
    };
    let sql = format!(
        "SELECT TABLE_NAME, AUTO_INCREMENT FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = '{}' AND AUTO_INCREMENT IS NOT NULL ORDER BY TABLE_NAME",
        schema_name.replace('\'', "\\'")
    );
    let rows = sqlx::query(&sql)
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    let mut result = Vec::new();
    for row in rows {
        let table_name: String = row.try_get(0).unwrap_or_default();
        let auto_increment: Option<u64> = row.try_get(1).unwrap_or(None);
        let column_sql = format!(
            "SELECT COLUMN_NAME FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = '{}' AND TABLE_NAME = '{}' AND EXTRA LIKE '%auto_increment%' LIMIT 1",
            schema_name.replace('\'', "\\'"),
            table_name.replace('\'', "\\'")
        );
        let column_row = sqlx::query(&column_sql)
            .fetch_optional(&mut conn)
            .await
            .ok()
            .flatten();
        let column_name = column_row
            .map(|row| row.try_get::<String, _>(0).unwrap_or_default())
            .unwrap_or_default();
        result.push(SequenceInfo {
            table_name,
            column_name,
            current_value: auto_increment.map(|value| value as i64).unwrap_or(1),
            seq_name: None,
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
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    validate_ident(schema)?;
    let sql = set_auto_increment_sql(schema, table, value);
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    Ok(())
}

pub(super) fn set_auto_increment_sql(schema: &str, table: &str, value: i64) -> String {
    let target = if schema.is_empty() {
        q_mysql(table)
    } else {
        format!("{}.{}", q_mysql(schema), q_mysql(table))
    };
    format!("ALTER TABLE {target} AUTO_INCREMENT = {value}")
}

pub(super) async fn list_partitions(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
) -> Result<Vec<PartitionInfo>, String> {
    use sqlx::Row;

    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    let schema_name = if schema.is_empty() {
        config.database.as_deref().unwrap_or("")
    } else {
        schema
    };
    let sql = format!(
        "SELECT PARTITION_NAME, PARTITION_METHOD, PARTITION_EXPRESSION, \
                PARTITION_DESCRIPTION, TABLE_ROWS, DATA_LENGTH, CREATE_TIME \
         FROM information_schema.PARTITIONS \
         WHERE TABLE_SCHEMA = '{}' AND TABLE_NAME = '{}' AND PARTITION_NAME IS NOT NULL \
         ORDER BY PARTITION_ORDINAL_POSITION",
        schema_name.replace('\'', "\\'"),
        table.replace('\'', "\\'")
    );
    let rows = sqlx::query(&sql)
        .fetch_all(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    let mut result = Vec::new();
    for row in rows {
        let name: String = row.try_get(0).unwrap_or_default();
        let method: String = row.try_get(1).unwrap_or_default();
        let expression: String = row.try_get(2).unwrap_or_default();
        let description: String = row.try_get(3).unwrap_or_default();
        let rows: Option<u64> = row.try_get(4).unwrap_or(None);
        let data_length: Option<u64> = row.try_get(5).unwrap_or(None);
        let created_time: Option<String> = row.try_get(6).unwrap_or(None);
        result.push(PartitionInfo {
            name,
            method,
            expression,
            description,
            row_count: rows.map(|value| value as i64).unwrap_or(0),
            data_length_mb: data_length
                .map(|value| value as f64 / 1_048_576.0)
                .unwrap_or(0.0),
            created_time: created_time.unwrap_or_default(),
        });
    }
    Ok(result)
}

pub(super) async fn drop_partition(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    partition_name: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    validate_ident(schema)?;
    let sql = drop_partition_sql(schema, table, partition_name);
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    Ok(())
}

pub(super) fn drop_partition_sql(schema: &str, table: &str, partition_name: &str) -> String {
    let table_ref = if schema.is_empty() {
        q_mysql(table)
    } else {
        format!("{}.{}", q_mysql(schema), q_mysql(table))
    };
    format!(
        "ALTER TABLE {table_ref} DROP PARTITION {}",
        q_mysql(partition_name)
    )
}

pub(super) async fn truncate_partition(
    config: &ConnConfig,
    password: Option<&str>,
    schema: &str,
    table: &str,
    partition_name: &str,
) -> Result<(), String> {
    let (mut conn, _tunnel) = mysql_connect(config, password).await?;
    validate_ident(schema)?;
    let sql = truncate_partition_sql(schema, table, partition_name);
    sqlx::query(&sql)
        .execute(&mut conn)
        .await
        .map_err(|error| format!("{error}"))?;
    Ok(())
}

pub(super) fn truncate_partition_sql(schema: &str, table: &str, partition_name: &str) -> String {
    let table_ref = if schema.is_empty() {
        q_mysql(table)
    } else {
        format!("{}.{}", q_mysql(schema), q_mysql(table))
    };
    format!(
        "ALTER TABLE {table_ref} TRUNCATE PARTITION {}",
        q_mysql(partition_name)
    )
}
