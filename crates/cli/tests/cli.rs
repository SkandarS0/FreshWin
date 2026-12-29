#![allow(clippy::disallowed_methods, clippy::expect_used, clippy::unwrap_used)]

use std::{
    error::Error,
    path::Path,
    process::{Command, Output},
};

fn run(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fwin"))
        .arg("--home")
        .arg(home)
        .args(args)
        .output()
        .expect("fwin process should start")
}

#[test]
fn dry_run_init_prints_preview_without_creating_or_claiming_initialization() {
    let temp = tempfile::tempdir().expect("temporary directory should be created");
    let home = temp.path().join("home");
    let output = run(&home, &["--dry-run", "init"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(output.status.success(), "{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("Would write"), "{stderr}");
    assert!(!stderr.contains("Initialized fwin home"));
    assert!(!home.exists());
}

#[test]
fn dry_run_new_keeps_the_result_path_and_quiet_hides_previews() {
    let temp = tempfile::tempdir().expect("temporary directory should be created");
    let home = temp.path().join("home");
    let project = home.join("Projects").join("demo");
    let output = run(&home, &["--dry-run", "--quiet", "new", "demo"]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stdout = stdout
        .trim()
        .strip_prefix("\\\\?\\")
        .unwrap_or(stdout.trim());
    assert_eq!(stdout, project.display().to_string());
    assert!(output.stderr.is_empty());
    assert!(!home.exists());
}

#[test]
fn dry_run_new_prints_its_preview_and_intended_result_path() {
    let temp = tempfile::tempdir().expect("temporary directory should be created");
    let home = temp.path().join("home");
    let project = home.join("Projects").join("demo");
    let output = run(&home, &["--dry-run", "new", "demo"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stdout = stdout
        .trim()
        .strip_prefix("\\\\?\\")
        .unwrap_or(stdout.trim());
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(output.status.success(), "{stderr}");
    assert_eq!(stdout, project.display().to_string());
    assert!(stderr.contains("Would write"), "{stderr}");
    assert!(!stderr.contains("Created project"));
    assert!(!home.exists());
}

#[test]
fn where_ignores_dry_run_and_still_prints_the_home_path() {
    let temp = tempfile::tempdir().expect("temporary directory should be created");
    let home = temp.path().join("home");
    let output = run(&home, &["--dry-run", "--quiet", "where"]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("{}\n", home.display())
    );
    assert!(output.stderr.is_empty());
    assert!(!home.exists());
}

#[test]
fn recovery_summary_is_reported_when_the_journal_directory_exists() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    let journal_dir = home.join(".fwin").join("journal");
    std::fs::create_dir_all(&journal_dir)?;

    let output = run(&home, &["init"]);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(stderr.contains("rolled back 0"));
    assert!(stderr.contains("rolled forward 0"));
    assert!(home.join("fwin.toml").is_file());
    Ok(())
}

#[test]
fn missing_journal_directory_does_not_print_a_recovery_summary() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    let output = run(&home, &["init"]);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(!stderr.contains("Recovered journals"));
    assert!(stderr.contains("Initialized fwin home"));
    assert!(home.join("fwin.toml").is_file());
    Ok(())
}

#[test]
fn failed_recovery_reports_each_failure_and_does_not_run_init() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    let journal_dir = home.join(".fwin").join("journal");
    std::fs::create_dir_all(&journal_dir)?;
    let journal = journal_dir.join("broken.journal");
    std::fs::write(&journal, b"not a journal\n")?;
    let second_journal = journal_dir.join("also-broken.journal");
    std::fs::write(&second_journal, b"still not a journal\n")?;

    let output = run(&home, &["init"]);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(!output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(stderr.contains(&journal.display().to_string()));
    assert!(stderr.contains(&second_journal.display().to_string()));
    assert!(stderr.contains("journal was rejected or could not be opened safely"));
    assert!(!home.join("fwin.toml").exists());
    Ok(())
}

#[test]
fn failed_recovery_blocks_new_before_printing_a_result_path() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    let journal_dir = home.join(".fwin").join("journal");
    std::fs::create_dir_all(&journal_dir)?;
    let journal = journal_dir.join("broken.journal");
    std::fs::write(&journal, b"not a journal\n")?;

    let output = run(&home, &["new", "demo"]);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(!output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(stderr.contains(&journal.display().to_string()));
    assert!(!home.join("Projects").join("demo").exists());
    Ok(())
}

#[test]
fn filesystem_error_includes_its_operating_system_cause() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    let internal = home.join(".fwin");
    std::fs::create_dir_all(&internal)?;

    let identity = Command::new("whoami").output()?;
    assert!(identity.status.success());
    let identity = String::from_utf8_lossy(&identity.stdout).trim().to_owned();
    let acl = Command::new("icacls")
        .arg(&internal)
        .arg("/deny")
        .arg(format!("{identity}:(AD)"))
        .output()?;
    assert!(
        acl.status.success(),
        "{}",
        String::from_utf8_lossy(&acl.stderr)
    );

    let output = run(&home, &["--quiet", "init"]);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(stderr.contains("os error"), "{stderr}");
    Ok(())
}
