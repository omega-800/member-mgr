use std::{
  collections::{HashMap, HashSet},
  sync::{Arc, LazyLock, Mutex},
};

use rusqlite::{Connection, params_from_iter};

use crate::config::{Config, curtime};

struct CachedDb {
  conn: Connection,
  columns: HashSet<String>,
  created: bool,
}

static CACHE: LazyLock<Mutex<HashMap<String, Arc<Mutex<CachedDb>>>>> =
  LazyLock::new(|| Mutex::new(HashMap::new()));

/// Collects the names of the existing columns of the `members` table. Returns
/// an empty set if the table does not exist yet.
fn existing_columns(db: &Connection)
                    -> Result<HashSet<String>, rusqlite::Error> {
  let mut stmt = db.prepare("PRAGMA table_info(members)")?;
  let cols = stmt.query_map([], |row| row.get::<_, String>(1))?
                 .collect::<Result<HashSet<_>, _>>()?;
  Ok(cols)
}

/// Gets the cached connection for `db_name`, opening it and reading its schema
/// on first use.
fn cached_db(db_name: &str) -> Result<Arc<Mutex<CachedDb>>, rusqlite::Error> {
  {
    let cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(db) = cache.get(db_name) {
      return Ok(Arc::clone(db));
    }
  }

  let db = Connection::open(db_name)?;
  let columns = existing_columns(&db)?;
  let created = !columns.is_empty();
  let db = Arc::new(Mutex::new(CachedDb { conn: db, columns, created }));
  {
    let mut cache =
      CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.insert(db_name.to_owned(), Arc::clone(&db));
  }
  Ok(db)
}

/// Inserts `data` as a row into the `members` table of the database at `db`,
/// creating the table first if `create_db` is set. Any columns present in
/// `data` but missing from the table are added with `ALTER TABLE ADD COLUMN`,
/// so a later request with more columns than an earlier one still succeeds.
pub fn insert_sql(config: &Config,
                  data: &mut HashMap<String, String>,
                  create_db: bool)
                  -> Result<String, rusqlite::Error> {
  let db_name = data.remove("db_name").unwrap_or_else(|| config.db.clone());

  let mut columns = Vec::with_capacity(data.len());
  let mut placeholders = Vec::with_capacity(data.len());
  let mut values = Vec::with_capacity(data.len());

  for (index, (key, value)) in data.iter().enumerate() {
    columns.push(key.as_str());
    placeholders.push(format!("?{}", index + 1));
    values.push(value);
  }

  let db = cached_db(&db_name)?;
  let mut db = db.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

  if create_db
     && !db.created
     && !db.conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master \
                             WHERE type = 'table' AND name = 'members')",
                            [],
                            |row| row.get(0))?
  {
    db.conn.execute(&format!("CREATE TABLE IF NOT EXISTS members ({})",
                              columns.join(", ")),
                     [])?;
    db.created = true;
    log_info!(config, "Created db {db_name}");
  }

  let missing = columns.iter()
                       .filter(|c| !db.columns.contains(**c))
                       .copied()
                       .collect::<Vec<_>>();
  for column in missing {
    let sql = format!("ALTER TABLE members ADD COLUMN \"{column}\"");
    db.conn.execute(&sql, [])?;
    db.columns.insert(column.to_string());
    log_info!(config, "Added column {column} to {db_name}");
  }

  let sql = format!("INSERT INTO members ({}) VALUES ({})",
                    columns.join(", "),
                    placeholders.join(", "));

  db.conn.execute(&sql, params_from_iter(values))?;
  drop(db);

  log_info!(config, "Insert into {db_name}");

  Ok(db_name)
}
