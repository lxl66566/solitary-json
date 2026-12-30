//! Parse strict JSON into serde structs and write it back.
//!
//! `#[serde(default)]` fills members the document omits and `Option` keeps
//! "absent" distinguishable from a default value.
//!
//! Usage: `cargo run --example typed`

use solitary_json::{de, ser};

const SAMPLE: &str = r#"{
  "name": "production",
  "log-level": "warn",
  "database": {
    "url": "postgres://localhost/app",
    "pool": 8
  }
}"#;

#[derive(Debug, serde::Deserialize, serde::Serialize)]
struct Config {
    #[serde(default)]
    name: String,
    #[serde(default = "default_workers")]
    workers: usize,
    #[serde(rename = "log-level", default)]
    log_level: LogLevel,
    #[serde(default)]
    database: Option<Database>,
}

fn default_workers() -> usize {
    4
}

#[derive(Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum LogLevel {
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
struct Database {
    url: String,
    pool: u32,
}

fn main() {
    let mut config: Config = de::from_str(SAMPLE).expect("valid JSON");
    println!("{config:#?}");
    assert_eq!(config.workers, 4);
    assert_eq!(config.log_level, LogLevel::Warn);

    config.workers = 16;
    config.log_level = LogLevel::Error;
    config.database = Some(Database {
        url: "postgres://localhost/app".into(),
        pool: 8,
    });

    let json = ser::to_string_pretty(&config).expect("config serializes");
    println!("{json}");

    // Round trip: the emitted JSON parses back into the same value.
    let reparsed: Config = de::from_str(&json).unwrap();
    assert_eq!(
        ser::to_string(&reparsed).unwrap(),
        ser::to_string(&config).unwrap()
    );
}
