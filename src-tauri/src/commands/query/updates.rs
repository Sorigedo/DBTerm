use super::CellRowUpdate;

pub(super) fn cell_update_sql(
    target: &str,
    change: &CellRowUpdate,
    mysql: bool,
    pg_types: Option<&[String]>,
) -> (String, String) {
    if mysql {
        super::mysql::cell_update_sql(target, change)
    } else if let Some(types) = pg_types {
        super::postgres::cell_update_sql(target, change, types)
    } else {
        super::sqlite::cell_update_sql(target, change)
    }
}
