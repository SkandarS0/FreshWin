//! Exercises the shared version handling through a small config that has two
//! versions. It doubles as a template for writing a real v1 -> v2 migration.

use serde::{Deserialize, Serialize};

use crate::{ConfigError, FileFormat, versioned};

#[derive(Debug, PartialEq, Deserialize, Serialize)]
struct SampleV1 {
    name: String,
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
struct SampleV2 {
    title: String,
    #[serde(default)]
    tags: Vec<String>,
}

impl From<SampleV1> for SampleV2 {
    fn from(old: SampleV1) -> Self {
        Self {
            title: old.name,
            tags: Vec::new(),
        }
    }
}

const LATEST: u32 = 2;

fn parse(text: &str, format: FileFormat) -> Result<SampleV2, ConfigError> {
    match versioned::peek_version(text, format, LATEST)? {
        1 => versioned::read::<SampleV1>(text, format, 1).map(Into::into),
        2 => versioned::read(text, format, 2),
        other => Err(ConfigError::UnknownVersion(other)),
    }
}

fn render(config: &SampleV2, format: FileFormat) -> Result<String, ConfigError> {
    versioned::write(config, format, LATEST)
}

fn sample() -> SampleV2 {
    SampleV2 {
        title: "demo".into(),
        tags: vec!["a".into(), "b".into()],
    }
}

fn migrated() -> SampleV2 {
    SampleV2 {
        title: "demo".into(),
        tags: Vec::new(),
    }
}

type TestResult = Result<(), Box<dyn std::error::Error>>;

const TOML_V1: &str = "version = \"1\"\nname = \"demo\"\n";

#[test]
fn migrates_v1_toml() -> TestResult {
    assert_eq!(parse(TOML_V1, FileFormat::Toml)?, migrated());
    Ok(())
}

#[test]
fn migrates_v1_json() -> TestResult {
    let text = r#"{ "version": "1", "name": "demo" }"#;
    assert_eq!(parse(text, FileFormat::Json)?, migrated());
    Ok(())
}

#[test]
fn latest_version_round_trips_in_both_formats() -> TestResult {
    for format in [FileFormat::Toml, FileFormat::Json] {
        let text = render(&sample(), format)?;
        assert_eq!(parse(&text, format)?, sample(), "{format:?}:\n{text}");
    }
    Ok(())
}

#[test]
fn rendered_text_leads_with_the_version() -> TestResult {
    let toml = render(&sample(), FileFormat::Toml)?;
    assert!(toml.starts_with("version = \"2\"\n"), "{toml}");

    let json = render(&sample(), FileFormat::Json)?;
    assert!(json.starts_with("{\n  \"version\": \"2\""), "{json}");
    Ok(())
}

#[test]
fn utf8_bom_is_ignored() -> TestResult {
    let text = format!("\u{feff}{TOML_V1}");
    assert_eq!(parse(&text, FileFormat::Toml)?, migrated());
    Ok(())
}

#[test]
fn rejects_a_newer_version() {
    assert!(matches!(
        parse("version = \"3\"\n", FileFormat::Toml),
        Err(ConfigError::UnsupportedVersion {
            found: 3,
            latest: 2
        })
    ));
}

#[test]
fn version_zero_is_unknown() {
    assert!(matches!(
        parse("version = \"0\"\n", FileFormat::Toml),
        Err(ConfigError::UnknownVersion(0))
    ));
}

#[test]
fn rejects_missing_version() {
    for text in ["", "  \n", "title = \"x\"\n"] {
        assert!(
            matches!(
                parse(text, FileFormat::Toml),
                Err(ConfigError::MissingVersion)
            ),
            "{text:?}"
        );
    }
    assert!(matches!(
        parse("", FileFormat::Json),
        Err(ConfigError::MissingVersion)
    ));
}

#[test]
fn rejects_non_canonical_versions() {
    for text in [
        "version = 1\n",
        "version = \"01\"\n",
        "version = \"+1\"\n",
        "version = \"v1\"\n",
        "version = \"\"\n",
        "version = \"99999999999\"\n",
    ] {
        assert!(
            matches!(
                parse(text, FileFormat::Toml),
                Err(ConfigError::InvalidVersion(_))
            ),
            "{text:?}"
        );
    }
}

#[test]
fn json_must_be_an_object() {
    for text in ["[]", "\"x\"", "7"] {
        assert!(
            matches!(parse(text, FileFormat::Json), Err(ConfigError::NotAnObject)),
            "{text:?}"
        );
    }
}

#[test]
fn syntax_errors_are_reported_as_syntax() {
    assert!(matches!(
        parse("version = ", FileFormat::Toml),
        Err(ConfigError::Syntax(_))
    ));
    assert!(matches!(
        parse("{", FileFormat::Json),
        Err(ConfigError::Syntax(_))
    ));
}

#[test]
fn invalid_body_names_the_version() {
    // Version 2 requires `title`.
    assert!(matches!(
        parse("version = \"2\"\n", FileFormat::Toml),
        Err(ConfigError::Invalid { version: 2, .. })
    ));
}
