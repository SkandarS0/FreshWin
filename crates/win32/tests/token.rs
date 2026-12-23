use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt, process::Command};

use fwin_win32::{Privilege, enable_privilege, is_elevated, is_trusted_journal, protect_journal};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn elevation_and_privilege_queries_succeed() -> TestResult {
    let _ = is_elevated()?;
    let first = enable_privilege(Privilege::Restore)?;
    assert_eq!(enable_privilege(Privilege::Restore)?, first);
    Ok(())
}

#[test]
fn protected_journal_rejects_an_everyone_write_grant() -> TestResult {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("journal");
    let access = 0x000f_0003;
    let mut options = OpenOptions::new();
    options.create_new(true).write(true).access_mode(access);
    let file = options.open(&path)?;
    protect_journal(&file)?;
    assert!(is_trusted_journal(&file)?);
    drop(file);

    let status = Command::new("icacls")
        .arg(&path)
        .args(["/grant", "*S-1-1-0:W"])
        .status()?;
    assert!(status.success());

    let file = OpenOptions::new().read(true).open(&path)?;
    assert!(!is_trusted_journal(&file)?);
    Ok(())
}
