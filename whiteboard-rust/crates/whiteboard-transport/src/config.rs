use anyhow::{ensure, Context, Result};
use std::path::PathBuf;

/// Deliberately does not implement Debug: credentials must never enter diagnostics.
pub struct Credentials {
    pub database: String,
    pub license: String,
}
pub struct Config {
    pub data_dir: PathBuf,
    pub credentials: Option<Credentials>,
}
impl Config {
    pub fn load() -> Result<Self> {
        Self::from_args(std::env::args().skip(1))
    }
    pub fn from_args(args: impl Iterator<Item = String>) -> Result<Self> {
        let mut args = args;
        let mut data_dir = PathBuf::from(".whiteboard-rust/default");
        let mut env_file = None;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--data-dir" => {
                    data_dir = PathBuf::from(args.next().context("--data-dir needs a directory")?)
                }
                "--env" => {
                    env_file = Some(PathBuf::from(args.next().context("--env needs a file")?))
                }
                _ => anyhow::bail!("Usage: whiteboard-app [--data-dir DIRECTORY] [--env FILE]"),
            }
        }
        // Explicit file only; environment takes precedence. No implicit repository .env discovery.
        let mut values = std::collections::HashMap::new();
        if let Some(path) = env_file {
            for entry in
                dotenvy::from_path_iter(path).context("Cannot read selected credentials file")?
            {
                let (k, v) = entry.map_err(|_|anyhow::anyhow!("Cannot parse selected credentials file; use KEY=VALUE entries with valid quoting"))?;
                values.insert(k, v);
            }
        }
        let value = |key: &str| {
            std::env::var(key)
                .ok()
                .or_else(|| values.get(key).cloned())
                .filter(|v| !v.trim().is_empty())
        };
        let db = value("DITTO_DATABASE_ID");
        let license = value("DITTO_LICENSE");
        let credentials = match (db, license) {
            (None, None) => None,
            (Some(database), Some(license)) => {
                ensure!(
                    uuid::Uuid::parse_str(&database).is_ok(),
                    "DITTO_DATABASE_ID must be a UUID"
                );
                ensure!(
                    license != "replace-with-your-offline-license-token",
                    "Set DITTO_LICENSE to a dedicated Whiteboard offline license"
                );
                Some(Credentials { database, license })
            }
            _ => anyhow::bail!(
                "Set both DITTO_DATABASE_ID and DITTO_LICENSE, or unset both for local preview"
            ),
        };
        Ok(Self {
            data_dir,
            credentials,
        })
    }
}
