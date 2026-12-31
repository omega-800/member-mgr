//! A tiny HTTP server that stores member submissions in SQLite.
//!
//! Submissions are sent as `application/x-www-form-urlencoded` POSTs to `/submit`.
//! Bearer auth and an Altcha anti-bot challenge can be enabled; with the `mail`
//! feature, a mail is sent for submissions containing an `email` field.

use std::{collections::HashMap, error::Error};

use rusqlite::{Connection, params_from_iter};
use tiny_http::{Request, Response, Server, StatusCode};

#[macro_use]
mod config;
use crate::config::{Config, SubmitErr, curtime};

#[cfg(feature = "altcha")]
mod altcha;

#[cfg(feature = "mail")]
mod mail;

fn main() {
    #[cfg(feature = "dotenvy")]
    dotenvy::dotenv().ok();

    let config = Config::new();

    log_info!(config, "Listening on {}", config.addr);
    #[cfg(feature = "altcha")]
    log_info!(config, "Using altcha: {}", config.altcha_config.use_altcha);
    log_info!(config, "Using token: {}", config.use_token);
    #[cfg(feature = "mail")]
    for (k, v) in &config.mail_configs {
        log_info!(config, "Using mail {k}: {}", v.use_mail);
    }

    let server = Server::http(&config.addr).unwrap();

    loop {
        let request = match server.recv() {
            Ok(request) => request,
            Err(e) => {
                log_err!("recv: {e}");
                continue;
            }
        };

        if let Err(e) = handle_request(request, &config) {
            log_err!("request: {e}");
        };
    }
}

/// Routes a single request to `/challenge` (with the `altcha` feature) or `/submit`.
fn handle_request(mut request: Request, config: &Config) -> Result<(), Box<dyn Error>> {
    log_info!(config, "request: {request:?}");

    let authorized = !config.use_token
        || request
            .headers()
            .iter()
            .find(|header| header.field.equiv("Authorization"))
            .and_then(|header| header.value.as_str().strip_prefix("Bearer "))
            .is_some_and(|received| received == config.token);

    if !authorized {
        request.respond(Response::from_string("Unauthorized").with_status_code(StatusCode(401)))?;

        return Err(
            SubmitErr::new(401, "Unauthorized".to_string(), "Unauthorized".to_string()).into(),
        );
    }

    let mut body = String::new();
    request.as_reader().read_to_string(&mut body)?;

    let path = request
        .url()
        .split_once('?')
        .map(|(path, _query)| path)
        .unwrap_or_else(|| request.url())
        .to_owned();

    match path.as_str() {
        #[cfg(feature = "altcha")]
        "/challenge" => {
            if config.altcha_config.use_altcha {
                crate::altcha::get_challenge(request, config)?;
            }
            log_info!(config, "altcha challenge: get");
            Ok(())
        }
        "/submit" => {
            let mut fields: HashMap<String, String> = match serde_urlencoded::from_str(&body) {
                Ok(fields) => fields,
                Err(err) => {
                    request.respond(
                        Response::from_string("Invalid form data".to_string())
                            .with_status_code(StatusCode(400)),
                    )?;
                    return Err(SubmitErr::new(
                        400,
                        format!("Invalid form data: {err}"),
                        "Invalid form data".to_string(),
                    )
                    .into());
                }
            };

            log_info!(config, "received: {fields:?}");

            #[cfg(feature = "altcha")]
            if config.altcha_config.use_altcha {
                if let Err(e) = crate::altcha::post_submit(config, &mut fields) {
                    request
                        .respond(Response::from_string(&e.2).with_status_code(StatusCode(e.0)))?;
                    return Err(e.into());
                };
                log_info!(config, "altcha challenge: success");
            }

            if fields.is_empty() {
                log_info!(config, "received no data");
            } else {
                let db_name = insert_sql(config, &mut fields, config.create_db)?;

                #[cfg(feature = "mail")]
                if let Some(email) = fields.get("email")
                    && let Err(err) = crate::mail::send_mail(config, email, &db_name, &fields)
                {
                    log_err!("mail to {email}: {err}");
                }

                log_info!(config, "wrote: {fields:?}");

                request.respond(Response::empty(StatusCode(200)))?;
            }

            Ok(())
        }
        _ => {
            request
                .respond(Response::from_string("Not Found").with_status_code(StatusCode(404)))?;

            Err(SubmitErr::new(404, format!("Not Found: {path}"), "Not found".to_string()).into())
        }
    }
}

/// Inserts `data` as a row into the `members` table of the database at `db`,
/// creating the table first if `create_db` is set.
fn insert_sql(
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

    let sql = format!(
        "INSERT INTO members ({}) VALUES ({})",
        columns.join(", "),
        placeholders.join(", "),
    );

    let res = db.execute(&sql, params_from_iter(values))?;
    log_info!(config, "Insert into {db_name}: {res}");

    Ok(db_name)
}
