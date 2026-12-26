use std::{env, ffi::OsString, path::PathBuf, str::FromStr};

use tracing::level_filters::LevelFilter;

const DEFAULT_DATABASE: &str = "data/patina.db";
const DEFAULT_PORT: u16 = 7284;

/// Settings, read from environment variables (0014).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub database: PathBuf,
    pub port: u16,
    pub log_level: LevelFilter,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{name} must be {expected}, but it is {value:?}")]
pub struct ConfigError {
    name: &'static str,
    expected: &'static str,
    value: OsString,
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Config::read(|name| env::var_os(name))
    }

    /// Takes the lookup as a function so that tests don't have to change the
    /// process's environment.
    fn read(var: impl Fn(&str) -> Option<OsString>) -> Result<Self, ConfigError> {
        Ok(Config {
            database: var("PATINA_DATABASE").map_or_else(|| DEFAULT_DATABASE.into(), PathBuf::from),
            port: parse(&var, "PATINA_PORT", "a port number")?.unwrap_or(DEFAULT_PORT),
            log_level: parse(&var, "PATINA_LOG", "off, error, warn, info, debug or trace")?
                .unwrap_or(LevelFilter::INFO),
        })
    }
}

/// `None` if the variable isn't set.
fn parse<T: FromStr>(
    var: impl Fn(&str) -> Option<OsString>,
    name: &'static str,
    expected: &'static str,
) -> Result<Option<T>, ConfigError> {
    let Some(value) = var(name) else {
        return Ok(None);
    };
    match value.to_str().and_then(|text| text.parse().ok()) {
        Some(parsed) => Ok(Some(parsed)),
        None => Err(ConfigError {
            name,
            expected,
            value,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
        Config::read(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.into())
        })
    }

    #[test]
    fn has_defaults() {
        let expected = Config {
            database: PathBuf::from("data/patina.db"),
            port: 7284,
            log_level: LevelFilter::INFO,
        };
        assert_eq!(read(&[]), Ok(expected));
    }

    #[test]
    fn reads_every_variable() {
        let config = read(&[
            ("PATINA_DATABASE", "elsewhere/money.db"),
            ("PATINA_PORT", "9000"),
            ("PATINA_LOG", "debug"),
        ])
        .unwrap();
        assert_eq!(config.database, PathBuf::from("elsewhere/money.db"));
        assert_eq!(config.port, 9000);
        assert_eq!(config.log_level, LevelFilter::DEBUG);
    }

    #[test]
    fn rejects_bad_values_and_names_the_variable() {
        for (name, value) in [
            ("PATINA_PORT", "http"),
            ("PATINA_PORT", "70000"),
            ("PATINA_LOG", "loud"),
        ] {
            let message = read(&[(name, value)]).unwrap_err().to_string();
            assert!(
                message.contains(name) && message.contains(value),
                "{message}"
            );
        }
    }
}
