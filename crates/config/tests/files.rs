#![allow(clippy::disallowed_methods)]

use std::fs;

use fwin_config::{Config, ConfigError, app::AppConfig, project::ProjectConfig};
use fwin_fs::Fs;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn app() -> AppConfig {
    AppConfig {
        project: "demo".into(),
    }
}

fn filesystem(dir: &tempfile::TempDir) -> Result<Fs, fwin_fs::FsError> {
    Fs::new(dir.path().join("journal"))
}

#[test]
fn write_then_read_round_trips_with_the_version_first() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");
    let filesystem = filesystem(&dir)?;

    let mut tx = filesystem.begin()?;
    app().write(&mut tx, &path)?;
    tx.commit()?;

    let text = fs::read_to_string(&path)?;
    assert!(text.starts_with("version = 1\n"), "{text}");
    assert_eq!(AppConfig::read(&path)?, app());
    Ok(())
}

#[test]
fn config_operations_work_in_fs_transaction_closures() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");
    let filesystem = filesystem(&dir)?;

    filesystem.transaction(|tx| app().write(tx, &path))?;
    let updated = filesystem
        .transaction(|tx| AppConfig::update(tx, &path, |config| config.project("other")))?;

    assert_eq!(updated.project, "other");
    assert_eq!(AppConfig::read(&path)?, updated);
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
    let config = ProjectConfig::parse("version = 1\n")?;
    assert_eq!(config, ProjectConfig::default());
    Ok(())
}

#[test]
fn project_config_round_trips() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("project.toml");
    let filesystem = filesystem(&dir)?;
    let config = ProjectConfig {
        description: "hello".into(),
    };

    let mut tx = filesystem.begin()?;
    config.write(&mut tx, &path)?;
    tx.commit()?;

    assert_eq!(ProjectConfig::read(&path)?, config);
    Ok(())
}

#[test]
fn create_leaves_an_existing_file_unchanged() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");
    let filesystem = filesystem(&dir)?;
    let mut tx = filesystem.begin()?;

    assert!(app().create(&mut tx, &path)?);
    assert!(
        !AppConfig {
            project: "other".into()
        }
        .create(&mut tx, &path)?
    );
    tx.commit()?;

    assert_eq!(AppConfig::read(&path)?, app());
    Ok(())
}

#[test]
fn write_errors_carry_the_config_path() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("directory");
    fs::create_dir(&path)?;
    let filesystem = filesystem(&dir)?;
    let mut tx = filesystem.begin()?;

    let error = app()
        .write(&mut tx, &path)
        .err()
        .ok_or("expected a write error")?;

    assert_eq!(error.path(), Some(path.as_path()));
    assert!(matches!(error.root(), ConfigError::Write(_)));
    Ok(())
}

#[test]
fn update_writes_the_edit_and_returns_the_new_config() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");
    let filesystem = filesystem(&dir)?;
    let mut tx = filesystem.begin()?;
    app().write(&mut tx, &path)?;
    tx.commit()?;

    let mut tx = filesystem.begin()?;
    let updated = AppConfig::update(&mut tx, &path, |c| c.project("other"))?;
    tx.commit()?;

    assert_eq!(updated.project, "other");
    assert_eq!(AppConfig::read(&path)?, updated);
    Ok(())
}

#[test]
fn update_does_not_create_a_missing_file() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");
    let filesystem = filesystem(&dir)?;
    let mut tx = filesystem.begin()?;

    let error = AppConfig::update(&mut tx, &path, |c| c)
        .err()
        .ok_or("expected an error")?;

    assert_eq!(error.path(), Some(path.as_path()));
    assert!(matches!(error.root(), ConfigError::Read(_)));
    assert!(!path.exists());
    tx.commit()?;
    Ok(())
}

#[test]
fn update_leaves_an_unreadable_file_alone() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");
    fs::write(&path, "version = = broken")?;
    let filesystem = filesystem(&dir)?;
    let mut tx = filesystem.begin()?;
    let mut edited = false;

    let error = AppConfig::update(&mut tx, &path, |c| {
        edited = true;
        c
    })
    .err()
    .ok_or("expected an error")?;

    assert!(matches!(error.root(), ConfigError::Syntax(_)));
    assert!(!edited, "edit must not run when the file cannot be read");
    assert_eq!(fs::read_to_string(&path)?, "version = = broken");
    tx.commit()?;
    Ok(())
}

#[test]
fn project_update_works_too() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("project.toml");
    let filesystem = filesystem(&dir)?;
    let mut tx = filesystem.begin()?;
    ProjectConfig::default().write(&mut tx, &path)?;
    tx.commit()?;

    let mut tx = filesystem.begin()?;
    let updated = ProjectConfig::update(&mut tx, &path, |c| c.description("hello"))?;
    tx.commit()?;

    assert_eq!(updated.description, "hello");
    assert_eq!(ProjectConfig::read(&path)?.description, "hello");
    Ok(())
}
#[test]
fn read_or_default_returns_default_only_when_missing() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");

    assert_eq!(AppConfig::read_or_default(&path)?, AppConfig::default());

    fs::write(&path, "not toml = = =")?;
    assert!(AppConfig::read_or_default(&path).is_err());
    Ok(())
}

#[test]
fn read_or_default_does_not_hide_non_not_found_read_errors() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");
    fs::write(&path, [0xff])?;

    let error = AppConfig::read_or_default(&path)
        .err()
        .ok_or("expected a read error")?;

    assert_eq!(error.path(), Some(path.as_path()));
    assert!(matches!(error.root(), ConfigError::Read(error) if !error.is_not_found()));
    Ok(())
}

#[test]
fn update_or_default_creates_file_and_parents() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("home").join("fwin.toml");
    let filesystem = filesystem(&dir)?;
    let mut tx = filesystem.begin()?;

    let config = AppConfig::update_or_default(&mut tx, &path, |c| c.project("demo"))?;
    tx.commit()?;

    assert_eq!(config.project, "demo");
    assert_eq!(AppConfig::read(&path)?, config);
    Ok(())
}

#[test]
fn update_or_default_does_not_hide_parse_errors() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("app.toml");
    fs::write(&path, "version = = broken")?;
    let filesystem = filesystem(&dir)?;
    let mut tx = filesystem.begin()?;
    let mut edited = false;

    let error = AppConfig::update_or_default(&mut tx, &path, |config| {
        edited = true;
        config
    })
    .err()
    .ok_or("expected a parse error")?;

    assert_eq!(error.path(), Some(path.as_path()));
    assert!(matches!(error.root(), ConfigError::Syntax(_)));
    assert!(!edited);
    assert_eq!(fs::read_to_string(&path)?, "version = = broken");
    tx.commit()?;
    Ok(())
}
