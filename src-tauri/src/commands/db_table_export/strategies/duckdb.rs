pub(super) fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub(super) fn sql_value(value: &Option<String>) -> String {
    super::quote_sql_value(value)
}

pub(super) fn transaction_begin() -> &'static str {
    "BEGIN;\n"
}

pub(super) fn transaction_commit() -> Option<&'static str> {
    Some("COMMIT;\n")
}

pub(super) fn build_table_reference(schema: &str, table: &str) -> (String, String, String) {
    let schema = if schema.is_empty() { "public" } else { schema };
    (
        schema.to_string(),
        table.to_string(),
        format!("{}.{}", quote_identifier(schema), quote_identifier(table)),
    )
}
