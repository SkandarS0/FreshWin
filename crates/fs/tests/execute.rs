use std::{fs, path::Path};

use fwin_fs::{Fs, FsError, Plan, Step};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn dir(path: &Path) -> Step {
    Step::CreateDir {
        path: path.to_path_buf(),
    }
}

fn file(path: &Path, text: &str, replace: bool) -> Step {
    Step::WriteFile {
        path: path.to_path_buf(),
        content: text.into(),
        replace,
    }
}

#[test]
fn creates_directories_and_files() -> TestResult {
    let root = tempfile::tempdir()?;
    let a = root.path().join("a");
    let b = a.join("b");
    let f = b.join("f.txt");
    let plan = Plan::from(vec![dir(&a), dir(&b), file(&f, "hi", false)]);

    let report = Fs::new().execute(&plan)?;

    assert_eq!(fs::read_to_string(&f)?, "hi");
    assert!(!report.dry_run);
    assert_eq!(
        (report.steps_done, report.dirs, report.files, report.bytes),
        (3, 2, 1, 2)
    );
    Ok(())
}

#[test]
fn create_dir_is_idempotent() -> TestResult {
    let root = tempfile::tempdir()?;
    let plan = Plan::from(vec![dir(root.path()), dir(root.path())]);

    assert_eq!(Fs::new().execute(&plan)?.dirs, 2);
    Ok(())
}

#[test]
fn a_new_file_never_replaces_an_existing_one() -> TestResult {
    let root = tempfile::tempdir()?;
    let f = root.path().join("f.txt");
    fs::write(&f, "old")?;

    let error = Fs::new()
        .execute(&Plan::from(vec![file(&f, "new", false)]))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error.root(), FsError::AlreadyExists(_)));
    assert!(matches!(
        error,
        FsError::Step {
            number: 1,
            total: 1,
            done: 0,
            ..
        }
    ));
    assert_eq!(fs::read_to_string(&f)?, "old");
    Ok(())
}

#[test]
fn replace_swaps_the_content_and_leaves_no_temp_file() -> TestResult {
    let root = tempfile::tempdir()?;
    let f = root.path().join("f.txt");
    fs::write(&f, "old")?;

    Fs::new().execute(&Plan::from(vec![file(&f, "new", true)]))?;

    assert_eq!(fs::read_to_string(&f)?, "new");
    assert_eq!(fs::read_dir(root.path())?.count(), 1);
    Ok(())
}

#[test]
fn a_directory_in_the_way_is_not_a_file() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("d");
    fs::create_dir(&path)?;

    for replace in [false, true] {
        let error = Fs::new()
            .execute(&Plan::from(vec![file(&path, "x", replace)]))
            .err()
            .ok_or("expected an error")?;
        assert!(matches!(error.root(), FsError::NotAFile(_)), "{replace}");
    }
    Ok(())
}

#[test]
fn a_file_in_the_way_is_not_a_directory() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f");
    fs::write(&path, "x")?;

    let error = Fs::new()
        .execute(&Plan::from(vec![dir(&path)]))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error.root(), FsError::NotADirectory(_)));
    Ok(())
}

#[test]
fn a_failure_reports_how_far_it_got() -> TestResult {
    let root = tempfile::tempdir()?;
    let made = root.path().join("made");
    let existing = root.path().join("existing.txt");
    fs::write(&existing, "old")?;
    let plan = Plan::from(vec![dir(&made), file(&existing, "new", false)]);

    let error = Fs::new().execute(&plan).err().ok_or("expected an error")?;

    assert!(matches!(
        error,
        FsError::Step {
            number: 2,
            total: 2,
            done: 1,
            ..
        }
    ));
    assert!(error.to_string().contains("step 2 of 2"), "{error}");
    assert!(made.is_dir(), "there is no rollback");
    Ok(())
}

#[test]
fn dry_run_changes_nothing_and_reports_the_plan() -> TestResult {
    let root = tempfile::tempdir()?;
    let a = root.path().join("a");
    let f = a.join("f.txt");
    let plan = Plan::from(vec![dir(&a), file(&f, "hi", false)]);

    let report = Fs::new().dry_run().execute(&plan)?;

    assert!(report.dry_run);
    assert_eq!(
        (report.steps_done, report.dirs, report.files, report.bytes),
        (2, 1, 1, 2)
    );
    assert!(!a.exists());
    Ok(())
}

fn copy(from: &Path, to: &Path, replace: bool) -> Step {
    Step::CopyFile {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        replace,
    }
}

#[test]
fn copy_file_copies_and_never_replaces_without_being_told() -> TestResult {
    let root = tempfile::tempdir()?;
    let (from, to) = (root.path().join("a"), root.path().join("b"));
    fs::write(&from, "data")?;

    Fs::new().execute(&Plan::from(vec![copy(&from, &to, false)]))?;
    assert_eq!(fs::read_to_string(&to)?, "data");

    fs::write(&from, "newer")?;
    let error = Fs::new()
        .execute(&Plan::from(vec![copy(&from, &to, false)]))
        .err()
        .ok_or("expected an error")?;
    assert!(matches!(error.root(), FsError::AlreadyExists(_)));
    assert_eq!(fs::read_to_string(&to)?, "data");

    Fs::new().execute(&Plan::from(vec![copy(&from, &to, true)]))?;
    assert_eq!(fs::read_to_string(&to)?, "newer");
    assert_eq!(fs::read_dir(root.path())?.count(), 2, "no temp file left");
    Ok(())
}

#[test]
fn copy_file_rejects_a_directory_source_and_a_missing_one() -> TestResult {
    let root = tempfile::tempdir()?;
    let to = root.path().join("to");
    let missing = root.path().join("missing");

    let error = Fs::new()
        .execute(&Plan::from(vec![copy(root.path(), &to, false)]))
        .err()
        .ok_or("expected an error")?;
    assert!(matches!(error.root(), FsError::NotAFile(_)));

    let error = Fs::new()
        .execute(&Plan::from(vec![copy(&missing, &to, false)]))
        .err()
        .ok_or("expected an error")?;
    assert_eq!(error.kind(), Some(std::io::ErrorKind::NotFound));
    assert!(!to.exists());
    Ok(())
}
