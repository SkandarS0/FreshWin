//! Exercises the shared version handling through a small config that has two
//! versions. It doubles as a template for writing a real v1 -> v2 migration.

use serde::{Deserialize, Serialize};

use crate::{Config, ConfigError, versioned};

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

impl Config for SampleV2 {
    const LATEST: u32 = 2;

    fn parse_version(version: u32, text: &str) -> Result<Self, ConfigError> {
        match version {
            1 => versioned::read::<SampleV1>(text, 1).map(Into::into),
            2 => versioned::read(text, 2),
            other => Err(ConfigError::UnknownVersion(other)),
        }
    }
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

const V1: &str = "version = 1\nname = \"demo\"\n";

#[test]
fn migrates_v1() -> TestResult {
    assert_eq!(SampleV2::parse(V1)?, migrated());
    Ok(())
}

#[test]
fn latest_version_round_trips() -> TestResult {
    let text = sample().render()?;
    assert_eq!(SampleV2::parse(&text)?, sample(), "{text}");
    Ok(())
}

#[test]
fn rendered_text_leads_with_the_version() -> TestResult {
    let text = sample().render()?;
    assert!(text.starts_with("version = 2\n"), "{text}");
    Ok(())
}

#[test]
fn utf8_bom_is_ignored() -> TestResult {
    assert_eq!(SampleV2::parse(&format!("\u{feff}{V1}"))?, migrated());
    Ok(())
}

#[test]
fn unknown_keys_are_ignored() -> TestResult {
    let text = format!("{V1}extra = \"x\"\n");
    assert_eq!(SampleV2::parse(&text)?, migrated());
    Ok(())
}

#[test]
fn rejects_a_newer_version() {
    assert!(matches!(
        SampleV2::parse("version = 3\n"),
        Err(ConfigError::UnsupportedVersion {
            found: 3,
            latest: 2
        })
    ));
}

#[test]
fn version_zero_is_unknown() {
    assert!(matches!(
        SampleV2::parse("version = 0\n"),
        Err(ConfigError::UnknownVersion(0))
    ));
}

#[test]
fn rejects_missing_version() {
    for text in ["", "  \n", "title = \"x\"\n"] {
        assert!(
            matches!(SampleV2::parse(text), Err(ConfigError::MissingVersion)),
            "{text:?}"
        );
    }
}

#[test]
fn version_must_be_a_non_negative_number() {
    for text in [
        "version = \"1\"\n",
        "version = -1\n",
        "version = 1.5\n",
        "version = 99999999999\n",
    ] {
        assert!(
            matches!(SampleV2::parse(text), Err(ConfigError::Syntax(_))),
            "{text:?}"
        );
    }
}

#[test]
fn syntax_errors_are_reported_as_syntax() {
    assert!(matches!(
        SampleV2::parse("version = "),
        Err(ConfigError::Syntax(_))
    ));
}

#[test]
fn invalid_body_names_the_version() {
    // Version 2 requires `title`.
    assert!(matches!(
        SampleV2::parse("version = 2\n"),
        Err(ConfigError::Invalid { version: 2, .. })
    ));
}
