#[cfg(feature = "mail")]
use std::collections::HashMap;
use std::{
  error::Error,
  time::{SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;

#[cfg(feature = "altcha")]
use crate::altcha::AltchaConfig;
#[cfg(feature = "mail")]
use crate::mail::MailConfig;

pub fn curtime() -> String {
  let Ok(seconds) =
    SystemTime::now().duration_since(UNIX_EPOCH).map(|s| s.as_secs())
  else {
    return String::new();
  };

  let seconds_today = seconds % 86_400;
  let hours = seconds_today / 3_600;
  let minutes = (seconds_today % 3_600) / 60;
  let secs = seconds_today % 60;

  format!("{hours:02}:{minutes:02}:{secs:02}")
}

macro_rules! log_err {
    ($($arg:tt)*) => {
        eprintln!("[{}] [ERR!] {}", curtime(), format_args!($($arg)*))
    };
}

macro_rules! log_info {
    ($config:expr, $($arg:tt)*) =>  {{
        let config = &$config;
        if config.log_info {
            println!("[{}] [INFO] {}", curtime(), format_args!($($arg)*))
        }
    }};
}

/// Server configuration.
///
/// Values are loaded through the [`config`] crate from the `MEMBER_MGR_*`
/// environment variables (with `MEMBER_MGR_CONFIG` pointing at an optional
/// config file when a file-format feature such as `yaml` or `toml` is enabled),
/// falling back to the defaults in [`Default`]. Nested values (e.g. the
/// per-database mail configs) use `__` as the separator, e.g.
/// `MEMBER_MGR_MAIL_CONFIGS__DEFAULT__FROM`.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Config {
  pub token: String,
  pub use_token: bool,
  pub addr: String,
  pub db: String,
  pub create_db: bool,
  pub log_info: bool,
  #[cfg(feature = "altcha")]
  #[serde(default, deserialize_with = "deserialize_altcha_config")]
  pub altcha: AltchaConfig,
  #[cfg(feature = "mail")]
  #[serde(default, deserialize_with = "deserialize_mail_configs")]
  pub mail_configs: HashMap<String, MailConfig>,
}

/// Deserializes `altcha_config`, treating a `null`/empty value as the default
/// [`AltchaConfig`] instead of erroring.
#[cfg(feature = "altcha")]
fn deserialize_altcha_config<'de, D>(deserializer: D)
                                     -> Result<AltchaConfig, D::Error>
  where D: serde::Deserializer<'de>
{
  let config = Option::<AltchaConfig>::deserialize(deserializer)?;
  Ok(config.unwrap_or_default())
}

/// Deserializes `mail_configs`, treating a `null`/empty value for any key as
/// the default [`MailConfig`] instead of erroring. This lets a YAML file
/// declare a per-database config as an empty block (e.g. `mail_configs:
/// {"/data/db.sqlite":}`) and rely on inheritance from the `default` config.
#[cfg(feature = "mail")]
fn deserialize_mail_configs<'de, D>(
  deserializer: D)
  -> Result<HashMap<String, MailConfig>, D::Error>
  where D: serde::Deserializer<'de>
{
  let entries =
    HashMap::<String, Option<MailConfig>>::deserialize(deserializer)?;
  Ok(entries.into_iter()
            .map(|(name, mail)| (name, mail.unwrap_or_default()))
            .collect())
}

impl Config {
  /// Builds the configuration by layering the `MEMBER_MGR_*` environment
  /// variables under the defaults, and then a config file (if enabled and
  /// `MEMBER_MGR_CONFIG` is set) on top. The config file therefore takes
  /// precedence; values it does not set fall back to environment variables
  /// and finally to the defaults in [`Default`].
  pub fn new() -> Self {
    let mut builder = config::Config::builder();

    builder = builder.add_source(
      config::Environment::with_prefix("MEMBER_MGR")
        .prefix_separator("_")
        .separator("__"),
    );

    #[cfg(any(feature = "yaml",
              feature = "json",
              feature = "json5",
              feature = "toml",
              feature = "ini",
              feature = "ron",))]
    {
      if let Ok(path) = std::env::var("MEMBER_MGR_CONFIG") {
        builder = builder.add_source(config::File::with_name(&path));
      }
    }

    #[allow(clippy::unwrap_used)]
    let config: Self =
      builder.build().and_then(config::Config::try_deserialize).unwrap();

    #[cfg(feature = "altcha")]
    assert!(config.altcha.validate().is_ok(), "Altcha config contains errors");

    #[cfg(feature = "mail")]
    let config = {
      let mut config = config;
      let default = config.mail_configs.get("default").cloned();
      for (name, mail) in &mut config.mail_configs {
        if name == "default" || !mail.inherit_default {
          continue;
        }
        if let Some(default) = &default {
          mail.inherit_from(default);
        }
      }
      config.mail_configs.retain(|name, mail| match mail.validate() {
                           Ok(()) => true,
                           Err(err) => {
                             eprintln!("[{}] [WARN] ignoring mail config \
                                        {name}: {err}",
                                       curtime());
                             false
                           }
                         });
      config
    };

    config
  }
}

impl Default for Config {
  fn default() -> Self {
    Self { token: "very-secret-token".to_owned(),
           use_token: false,
           addr: "0.0.0.0:1234".to_owned(),
           db: "members.db".to_owned(),
           log_info: true,
           create_db: true,
           #[cfg(feature = "altcha")]
           altcha: AltchaConfig::default(),
           #[cfg(feature = "mail")]
           mail_configs: HashMap::new() }
  }
}

/// An error carrying an HTTP status code, an internal log message, and a
/// client-facing message.
#[derive(Debug)]
pub struct SubmitErr(pub u16, pub String, pub String);

impl SubmitErr {
  /// Creates a new error with the given HTTP status code, internal log
  /// message, and client-facing message.
  pub fn new(code: u16,
             internal_message: impl Into<String>,
             message: impl Into<String>)
             -> Self {
    Self(code, internal_message.into(), message.into())
  }
}

impl core::fmt::Display for SubmitErr {
  fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    write!(formatter, "{}", self.1)
  }
}

impl Error for SubmitErr {}
