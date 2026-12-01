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

#[test]
fn update_edits_in_place_and_returns_the_closure_result() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");
    app().write(&path)?;

    let old = AppConfig::update(&path, |c| std::mem::replace(&mut c.project, "other".into()))?;

    assert_eq!(old, "demo");
    assert_eq!(AppConfig::read(&path)?.project, "other");
    Ok(())
}

#[test]
fn update_as_keeps_the_format() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.json");
    app().write_as(&path, FileFormat::Json)?;

    AppConfig::update_as(&path, FileFormat::Json, |c| c.project = "other".into())?;

    assert_eq!(
        AppConfig::read_as(&path, FileFormat::Json)?.project,
        "other"
    );
    Ok(())
}

#[test]
fn update_does_not_create_a_missing_file() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");

    let error = AppConfig::update(&path, |_| ())
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error.root(), ConfigError::Read(_)));
    assert!(!path.exists());
    Ok(())
}

#[test]
fn update_leaves_an_unreadable_file_alone() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");
    fs::write(&path, "version = = broken")?;
    let mut edited = false;

    let error = AppConfig::update(&path, |_| edited = true)
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error.root(), ConfigError::Syntax(_)));
    assert!(!edited, "edit must not run when the file cannot be read");
    assert_eq!(fs::read_to_string(&path)?, "version = = broken");
    Ok(())
}

#[test]
fn project_update_works_too() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("project.toml");
    ProjectConfig::default().write(&path)?;

    ProjectConfig::update(&path, |c| c.description = "hello".into())?;

    assert_eq!(ProjectConfig::read(&path)?.description, "hello");
    Ok(())
}
