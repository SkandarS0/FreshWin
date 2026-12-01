use std::fs;

use fwin_config::{ConfigError, FileFormat, app::AppConfig, project::ProjectConfig};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn app() -> AppConfig {
    AppConfig {
        project: "demo".into(),
    }
}

#[test]
fn toml_is_the_default_format() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");

    app().write(&path)?;

    let text = fs::read_to_string(&path)?;
    assert!(text.starts_with("version = \"1\"\n"), "{text}");
    assert_eq!(AppConfig::read(&path)?, app());
    Ok(())
}

#[test]
fn json_is_opt_in_and_never_guessed_from_the_extension() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.json");

    app().write_as(&path, FileFormat::Json)?;

    assert!(fs::read_to_string(&path)?.trim_start().starts_with('{'));
    assert_eq!(AppConfig::read_as(&path, FileFormat::Json)?, app());

    // `read` means TOML, whatever the file is called.
    let error = AppConfig::read(&path).err().ok_or("expected an error")?;
    assert!(matches!(error.root(), ConfigError::Syntax(_)));
    Ok(())
}

#[test]
fn errors_carry_the_file_path() -> TestResult {
    let dir = tempfile::tempdir()?;
    let missing = dir.path().join("missing.toml");

    let error = ProjectConfig::read(&missing)
        .err()
        .ok_or("expected an error")?;

    assert_eq!(error.path(), Some(missing.as_path()));
    assert!(matches!(error.root(), ConfigError::Read(_)));
    Ok(())
}

#[test]
fn project_description_is_optional() -> TestResult {
    let config = ProjectConfig::parse("version = \"1\"\n", FileFormat::Toml)?;
    assert_eq!(config, ProjectConfig::default());
    Ok(())
}

#[test]
fn project_config_round_trips() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("project.toml");
    let config = ProjectConfig {
        description: "hello".into(),
    };

    config.write(&path)?;

    assert_eq!(ProjectConfig::read(&path)?, config);
    Ok(())
}
