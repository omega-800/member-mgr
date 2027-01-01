 #![warn(
     clippy::all,
     clippy::restriction,
     clippy::pedantic,
     clippy::nursery,
     clippy::cargo,
 )]
//! A tiny HTTP server that stores member submissions in SQLite.
//!
//! Submissions are sent as `application/x-www-form-urlencoded` POSTs to `/submit`.
//! Bearer auth and an Altcha anti-bot challenge can be enabled; with the `mail`
//! feature, a mail is sent for submissions containing an `email` field.

use std::{collections::HashMap, error::Error};

use tiny_http::{Request, Response, Server, StatusCode};

#[macro_use]
mod config;
use crate::config::{Config, SubmitErr, curtime};

mod sql;
use crate::sql::insert_sql;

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
