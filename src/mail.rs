//! Sends plain-text mails for submissions containing an `email` field.
//!
//! Mailing is configured through the [`config`] crate under the
//! `mail` key, where each sub-key is either `default` or a lowercased
//! sqlite database name to override the default for submissions written to
//! that database. With environment variables, nested values use `__` as the
//! separator, e.g.:
//!
//! ```sh
//! MEMBER_MGR_MAIL__DEFAULT__FROM='you@example.com'
//! MEMBER_MGR_MAIL__DEFAULT__SUBJECT='Welcome {{name}}'
//! MEMBER_MGR_MAIL__DEFAULT__BODY_PATH='./welcome.txt'
//! ```
//!
//! Valid keys: `from` (required), `from_name`, `subject` (required),
//! `body_path` (required), `smtp_host`, `smtp_port`, `smtp_username` and
//! `smtp_password` (must be set together).
//!
//! Optionally, `additional_receiver`, `additional_subject` and
//! `additional_body_path` (must be set together) add a second mail that is
//! always sent to the same fixed recipient, e.g. an administrative
//! notification. It uses the same sender and SMTP settings as the primary mail.
//!
//! Any key that a db-specific config leaves unset (empty string / `None`, or
//! the `smtp_host` default `localhost`) is inherited from the `default` config
//! when `inherit_default` is `true` (the default), so a per-database config
//! only needs to override the fields that differ. Set `inherit_default: false`
//! on a specific config to disable inheritance for it.

use std::{
  collections::HashMap,
  error::Error,
  fmt::Write,
  fs,
  sync::{Arc, LazyLock, Mutex},
};

use lettre::{
  Message, SmtpTransport, Transport as _,
  message::{Mailbox, header::ContentType},
  transport::smtp::authentication::Credentials,
};
use serde::Deserialize;
use upon::{Value, fmt};

use crate::{Config, curtime};

/// Configuration of one named mail setup, deserialized from the `mail`
/// map.
#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct MailConfig {
  pub use_mail: bool,
  /// When `true` (default), a db-specific config inherits any unset field from
  /// the `default` config. Set to `false` to make the config standalone.
  pub inherit_default: bool,
  from: String,
  from_name: Option<String>,
  subject: String,
  body_path: String,
  smtp_host: String,
  smtp_port: Option<u16>,
  smtp_username: Option<String>,
  smtp_password: Option<String>,
  additional_receiver: Option<String>,
  additional_subject: Option<String>,
  additional_body_path: Option<String>,
  root_template: Option<String>,
}

impl Default for MailConfig {
  fn default() -> Self {
    Self { use_mail: true,
           inherit_default: true,
           from: String::new(),
           from_name: None,
           subject: String::new(),
           body_path: String::new(),
           smtp_host: "localhost".to_owned(),
           smtp_port: None,
           smtp_username: None,
           smtp_password: None,
           additional_receiver: None,
           additional_subject: None,
           additional_body_path: None,
           root_template: None }
  }
}

impl MailConfig {
  /// Fills in any field that is currently unset (empty string, `None`, or the
  /// default `smtp_host`) from `default`. `use_mail` and `inherit_default` are
  /// left untouched.
  pub fn inherit_from(&mut self, default: &Self) {
    if self.from.is_empty() {
      self.from.clone_from(&default.from);
    }
    if self.from_name.is_none() {
      self.from_name.clone_from(&default.from_name);
    }
    if self.subject.is_empty() {
      self.subject.clone_from(&default.subject);
    }
    if self.body_path.is_empty() {
      self.body_path.clone_from(&default.body_path);
    }
    if self.smtp_host == "localhost" {
      self.smtp_host.clone_from(&default.smtp_host);
    }
    if self.smtp_port.is_none() {
      self.smtp_port = default.smtp_port;
    }
    if self.smtp_username.is_none() {
      self.smtp_username.clone_from(&default.smtp_username);
    }
    if self.smtp_password.is_none() {
      self.smtp_password.clone_from(&default.smtp_password);
    }
    if self.additional_receiver.is_none() {
      self.additional_receiver.clone_from(&default.additional_receiver);
    }
    if self.additional_subject.is_none() {
      self.additional_subject.clone_from(&default.additional_subject);
    }
    if self.additional_body_path.is_none() {
      self.additional_body_path.clone_from(&default.additional_body_path);
    }
    if self.root_template.is_none() {
      self.root_template.clone_from(&default.root_template);
    }
  }

  /// Validates the deserialized config.
  ///
  /// # Errors
  ///
  /// Fails if a required field (`from`, `subject`, `body_path`) is missing,
  /// `smtp_port` is not a valid port, `smtp_username`/`smtp_password` are set
  /// without each other, or the `additional_*` fields are only partially set.
  pub fn validate(&self) -> Result<(), String> {
    if self.from.is_empty() {
      return Err("missing 'from'".to_owned());
    }
    if self.subject.is_empty() {
      return Err("missing 'subject'".to_owned());
    }
    if self.body_path.is_empty() {
      return Err("missing 'body_path'".to_owned());
    }
    if self.smtp_username.is_some() != self.smtp_password.is_some() {
      return Err(
        "smtp_username and smtp_password must be set together".to_owned(),
      );
    }
    if self.additional_receiver.is_some() != self.additional_subject.is_some()
       || self.additional_receiver.is_some()
          != self.additional_body_path.is_some()
    {
      return Err("additional_receiver, additional_subject and \
                  additional_body_path must be set together"
                                                            .to_owned());
    }
    Ok(())
  }
}

fn escape_html(f: &mut fmt::Formatter<'_>, value: &Value) -> fmt::Result {
  match value {
    Value::String(s) => {
      let mut escaped = String::with_capacity(s.len());

      for ch in s.chars() {
        match ch {
          '&' => escaped.push_str("&amp;"),
          '<' => escaped.push_str("&lt;"),
          '>' => escaped.push_str("&gt;"),
          '"' => escaped.push_str("&quot;"),
          '\'' => escaped.push_str("&#x27;"),
          _ => escaped.push(ch),
        }
      }
      write!(f, "{escaped}")?;
    }
    v => fmt::default(f, v)?,
  }
  Ok(())
}

fn escape_ascii(f: &mut fmt::Formatter<'_>, value: &Value) -> fmt::Result {
  match value {
    Value::String(s) => write!(f, "{}", s.as_bytes().escape_ascii())?,
    v => fmt::default(f, v)?,
  }
  Ok(())
}

#[cfg(feature = "upon")]
static ENGINE: LazyLock<upon::Engine<'static>> = LazyLock::new(|| {
  let mut engine = upon::Engine::new();

  engine.add_formatter("escape_ascii", escape_ascii);
  engine.add_formatter("escape_html", escape_html);
  engine.set_default_formatter(&escape_html);

  engine.add_function("lower", str::to_lowercase);
  engine.add_function("upper", str::to_uppercase);
  engine.add_function("capitalize", |s: &str| {
          let mut c = s.chars();
          c.next().map_or_else(String::new, |f| {
                    f.to_uppercase().collect::<String>() + c.as_str()
                  })
        });
  engine.add_function("eq", upon::Value::eq);
  engine.add_function("ne", upon::Value::ne);
  engine.add_function("abs", i64::abs);
  engine.add_function("gt", |a: i64, b: i64| a > b);
  engine.add_function("ge", |a: i64, b: i64| a >= b);
  engine.add_function("lt", |a: i64, b: i64| a < b);
  engine.add_function("le", |a: i64, b: i64| a <= b);
  engine.add_function("add", |a: i64, b: i64| a + b);
  engine.add_function("sub", |a: i64, b: i64| a - b);
  engine.add_function("mul", |a: i64, b: i64| a * b);
  engine.add_function("div", |a: i64, b: i64| a / b);

  engine
});

/// Replaces `{{key}}` placeholders in `template` with the values from `values`.
pub fn replace_placeholders(template: &str,
                            values: &HashMap<String, String>)
                            -> Result<String, Box<dyn Error>> {
  #[cfg(feature = "upon")]
  {
    use std::collections::BTreeMap;

    use upon::Value;

    let compiled = ENGINE.compile(template)?;

    Ok(
      compiled
        .render_from(&ENGINE, &Value::from(
          values
            .iter()
            .map(|(k, v)| (k.clone(), Value::from(v.as_str())))
            .collect::<BTreeMap<String, Value>>(),
        ))
        .to_string()?,
    )
  }

  #[cfg(not(feature = "upon"))]
  {
    let mut result = template.to_owned();
    for (key, value) in values {
      result = result.replace(&format!("{{{{{key}}}}}"), value);
    }
    Ok(result)
  }
}

fn build_mailer(mail_config: &MailConfig)
                -> Result<SmtpTransport, Box<dyn Error>> {
  let mut mailer = SmtpTransport::relay(&mail_config.smtp_host)?;
  if let Some(port) = mail_config.smtp_port {
    mailer = mailer.port(port);
  }
  if let (Some(username), Some(password)) =
    (&mail_config.smtp_username, &mail_config.smtp_password)
  {
    mailer =
      mailer.credentials(Credentials::new(username.clone(), password.clone()));
  }
  Ok(mailer.build())
}

static MAILERS: LazyLock<Mutex<HashMap<String, Arc<SmtpTransport>>>> =
  LazyLock::new(|| Mutex::new(HashMap::new()));

fn get_mailer(mail_config: &MailConfig)
              -> Result<Arc<SmtpTransport>, Box<dyn Error>> {
  let key = format!("{}:{:?}:{:?}",
                    mail_config.smtp_host,
                    mail_config.smtp_port,
                    mail_config.smtp_username);

  let mut mailers =
    MAILERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
  if let Some(mailer) = mailers.get(&key) {
    return Ok(Arc::clone(mailer));
  }
  let mailer = Arc::new(build_mailer(mail_config)?);
  mailers.insert(key, Arc::clone(&mailer));
  drop(mailers);
  Ok(mailer)
}

fn build_email(mail_config: &MailConfig,
               to_name: Option<&str>,
               to: &str,
               subject: &str,
               body: &str)
               -> Result<Message, Box<dyn Error>> {
  Ok(Message::builder().from(Mailbox::new(mail_config.from_name.clone(),
                                          mail_config.from.parse()?))
                       .to(Mailbox::new(to_name.map(str::to_owned),
                                        to.parse()?))
                       .subject(subject)
                       .header(ContentType::TEXT_HTML)
                       .body(body.to_owned())?)
}

fn send_one(mailer: &SmtpTransport,
            mail_config: &MailConfig,
            to_name: Option<&str>,
            to: &str,
            subject: &str,
            body_path: &str,
            data: &HashMap<String, String>)
            -> Result<(), Box<dyn Error>> {
  let body = fs::read_to_string(body_path).map_err(|e| {
                                            format!("failed to read body file \
                                                     {body_path}: {e}")
                                          })?;
  let body = replace_placeholders(&body, data)?;
  let body = if let Some(template) =
    mail_config.root_template.as_ref().and_then(|f| fs::read_to_string(f).ok())
  {
    replace_placeholders(&template,
                         &HashMap::from([("body".to_string(), body)]))?
  } else {
    body
  };
  let email = build_email(mail_config,
                          to_name,
                          to,
                          &replace_placeholders(subject, data)?,
                          &body)?;
  mailer.send(&email).map(|_| ()).map_err(Into::into)
}

/// Sends a mail to `to` (display name `to_name`) using the mail config matching
/// the lowercased name of the sqlite database `db` the submission was written
/// to, falling back to the `default` config.
///
/// If the matching mail config defines `additional_*` fields, a second mail is
/// always sent to that fixed recipient as well. The subject and body file of
/// each mail have their `{{placeholder}}`s substituted with the values from
/// `data`.
///
/// # Errors
///
/// Fails if no matching mail config exists, a body file cannot be read, or a
/// mail cannot be sent over SMTP. Both mails are attempted even if one of them
/// fails.
pub fn send_mail(config: &Config,
                 to: &str,
                 db: &str,
                 data: &HashMap<String, String>)
                 -> Result<(), Box<dyn Error>> {
  let mail_config = config.mail
                          .get(&db.to_lowercase())
                          .or_else(|| config.mail.get("default"))
                          .ok_or_else(|| {
                            format!("no mail config found for db {db} or for \
                                     default")
                          })?;

  let mailer = get_mailer(mail_config)?;

  let to_name = data.get("name").cloned().unwrap_or_default();

  let primary = send_one(&mailer,
                         mail_config,
                         (!to_name.is_empty()).then_some(&to_name),
                         to,
                         &mail_config.subject,
                         &mail_config.body_path,
                         data);
  log_info!(config, "sent mail to {to}");

  let additional = match (&mail_config.additional_receiver,
                          &mail_config.additional_subject,
                          &mail_config.additional_body_path)
  {
    (Some(receiver), Some(subject), Some(body_path)) => {
      let res = send_one(&mailer,
                         mail_config,
                         None,
                         receiver,
                         subject,
                         body_path,
                         data);
      if matches!(res, Ok(())) {
        log_info!(config, "sent additional mail to {receiver}");
      }
      res
    }
    _ => Ok(()),
  };

  primary.and(additional)
}
