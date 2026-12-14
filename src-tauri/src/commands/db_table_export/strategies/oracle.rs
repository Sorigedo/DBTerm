pub(super) fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub(super) fn sql_value(value: &Option<String>) -> String {
    super::quote_sql_value(value)
}

pub(super) fn transaction_begin() -> &'static str {
    ""
}

pub(super) fn transaction_commit() -> Option<&'static str> {
    None
}

pub(super) fn build_table_reference(schema: &str, table: &str) -> (String, String, String) {
    let schema = schema.to_uppercase();
    let table = table.to_uppercase();
    let reference = if schema.is_empty() {
        quote_identifier(&table)
    } else {
        format!("{}.{}", quote_identifier(&schema), quote_identifier(&table))
    };
    (schema, table, reference)
}
