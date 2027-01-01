use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, params_from_iter};

use crate::config::{Config, curtime};

/// Collects the names of the existing columns of the `members` table. Returns an
/// empty set if the table does not exist yet.
fn existing_columns(db: &Connection) -> Result<HashSet<String>, rusqlite::Error> {
    let mut stmt = db.prepare("PRAGMA table_info(members)")?;
    let cols = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<HashSet<_>, _>>()?;
    Ok(cols)
}

/// Inserts `data` as a row into the `members` table of the database at `db`,
/// creating the table first if `create_db` is set. Any columns present in `data`
/// but missing from the table are added with `ALTER TABLE ADD COLUMN`, so a later
/// request with more columns than an earlier one still succeeds.
pub fn insert_sql(
    config: &Config,
    data: &mut HashMap<String, String>,
    create_db: bool,
) -> Result<String, rusqlite::Error> {
    let db_name = data.remove("db_name").unwrap_or_else(|| config.db.clone());

    let db = Connection::open(&db_name).unwrap();

    let mut columns = Vec::with_capacity(data.len());
    let mut placeholders = Vec::with_capacity(data.len());
    let mut values = Vec::with_capacity(data.len());

    for (index, (key, value)) in data.iter().enumerate() {
        columns.push(key.as_str());
        placeholders.push(format!("?{}", index + 1));
        values.push(value);
    }

    if create_db {
        let sql = format!(
            "CREATE TABLE IF NOT EXISTS members ({})",
            columns.join(", ")
        );
        db.execute(&sql, [])?;
        log_info!(config, "Created db {db_name}");
    }

    let existing = existing_columns(&db)?;
    for column in &columns {
        if !existing.contains(*column) {
            let sql = format!("ALTER TABLE members ADD COLUMN \"{column}\"");
            db.execute(&sql, [])?;
            log_info!(config, "Added column {column} to {db_name}");
        }
    }

    let sql = format!(
        "INSERT INTO members ({}) VALUES ({})",
        columns.join(", "),
        placeholders.join(", "),
    );

    let res = db.execute(&sql, params_from_iter(values))?;
    log_info!(config, "Insert into {db_name}: {res}");

    Ok(db_name)
}
