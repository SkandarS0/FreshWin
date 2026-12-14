use std::fs;

use fwin_fs::{Copy, CreateFile, Fs, FsError, Plan, Step, WriteOutcome};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn changes_inside_the_scope_are_allowed() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;
    let path = home.join("a").join("f.txt");

    let outcome = Fs::scoped(&home)?.run(CreateFile::new(&path).content("hi"))?;

    assert_eq!(outcome, WriteOutcome::Created);
    assert_eq!(fs::read_to_string(&path)?, "hi");
    Ok(())
}

#[test]
fn changes_outside_the_scope_are_refused_while_planning() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;
    let outside = root.path().join("other").join("f.txt");

    let error = Fs::scoped(&home)?
        .run(CreateFile::new(&outside))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::OutsideScope { .. }), "{error}");
    assert!(!root.path().join("other").exists());
    Ok(())
}

#[test]
fn a_sibling_with_the_same_prefix_is_outside() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;

    let error = Fs::scoped(&home)?
        .plan(&CreateFile::new(root.path().join("home-evil").join("f")))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::OutsideScope { .. }));
    Ok(())
}

#[test]
fn dot_dot_cannot_escape() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;
    let sneaky = home.join("..").join("other").join("f.txt");

    let error = Fs::scoped(&home)?
        .plan(&CreateFile::new(&sneaky))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::OutsideScope { .. }));
    Ok(())
}

#[test]
fn reading_outside_the_scope_is_allowed() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;
    let iso = root.path().join("win.iso");
    fs::write(&iso, "iso")?;
    let to = home.join("Iso").join("In").join("win.iso");

    Fs::scoped(&home)?.run(Copy::new(&iso, &to))?;

    assert_eq!(fs::read_to_string(&to)?, "iso");
    Ok(())
}

#[test]
fn a_plan_is_checked_before_any_step_runs() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;
    let inside = home.join("made");
    let outside = root.path().join("outside.txt");
    let plan = Plan::from(vec![
        Step::CreateDir {
            path: inside.clone(),
        },
        Step::WriteFile {
            path: outside.clone(),
            content: "x".into(),
            replace: false,
        },
    ]);

    let error = Fs::scoped(&home)?
        .execute(&plan)
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::OutsideScope { .. }));
    assert!(!inside.exists(), "step 1 must not have run");
    assert!(!outside.exists());
    Ok(())
}

#[test]
fn dry_run_keeps_the_scope() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;

    let error = Fs::scoped(&home)?
        .dry_run()
        .run(CreateFile::new(root.path().join("f.txt")))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::OutsideScope { .. }));
    Ok(())
}

#[test]
fn the_scope_root_need_not_exist_yet() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("not-yet");
    let path = home.join("fwin.toml");

    let outcome = Fs::scoped(&home)?.run(CreateFile::new(&path))?;

    assert_eq!(outcome, WriteOutcome::Created);
    assert!(path.is_file());
    Ok(())
}

#[test]
fn a_drive_root_is_refused_as_a_scope() -> TestResult {
    let temp = std::env::temp_dir();
    let drive_root = temp.ancestors().last().ok_or("no root")?;

    let error = Fs::scoped(drive_root).err().ok_or("expected an error")?;

    assert!(matches!(error, FsError::Invalid { .. }));
    Ok(())
}

#[cfg(windows)]
#[test]
fn a_symlink_inside_the_scope_cannot_lead_out_of_it() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    let outside = root.path().join("outside");
    fs::create_dir(&home)?;
    fs::create_dir(&outside)?;
    let link = home.join("link");
    if std::os::windows::fs::symlink_dir(&outside, &link).is_err() {
        eprintln!("skipped: creating symlinks needs developer mode or elevation");
        return Ok(());
    }

    let error = Fs::scoped(&home)?
        .run(CreateFile::new(link.join("f.txt")))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::OutsideScope { .. }));
    assert!(!outside.join("f.txt").exists());
    Ok(())
}
