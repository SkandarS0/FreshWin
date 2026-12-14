use std::{fs, io};

use fwin_fs::{Backup, Copy, Fs, FsError, Overwrite, Step, WriteOutcome};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn a_new_target_plans_missing_parents_then_a_create_new_copy() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("src.txt");
    fs::write(&from, "data")?;
    let a = root.path().join("a");
    let to = a.join("dst.txt");

    let plan = Fs::new().plan(&Copy::new(&from, &to))?;

    assert_eq!(
        plan.steps(),
        &[
            Step::CreateDir { path: a },
            Step::CopyFile {
                from,
                to,
                replace: false,
            },
        ]
    );
    Ok(())
}

#[test]
fn run_copies_the_content_and_keeps_the_source() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("src.txt");
    let to = root.path().join("a").join("dst.txt");
    fs::write(&from, "data")?;

    let outcome = Fs::new().run(Copy::new(&from, &to))?;

    assert_eq!(outcome, WriteOutcome::Created);
    assert_eq!(fs::read_to_string(&to)?, "data");
    assert_eq!(fs::read_to_string(&from)?, "data");
    Ok(())
}

#[test]
fn an_existing_target_fails_by_default_and_is_untouched() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("src.txt");
    let to = root.path().join("dst.txt");
    fs::write(&from, "new")?;
    fs::write(&to, "old")?;

    let error = Fs::new()
        .run(Copy::new(&from, &to))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::AlreadyExists(_)));
    assert_eq!(fs::read_to_string(&to)?, "old");
    Ok(())
}

#[test]
fn skip_plans_nothing_and_reports_skipped() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("src.txt");
    let to = root.path().join("dst.txt");
    fs::write(&from, "new")?;
    fs::write(&to, "old")?;
    let op = Copy::new(&from, &to).overwrite(Overwrite::Skip);

    assert!(Fs::new().plan(&op)?.is_empty());
    assert_eq!(Fs::new().run(op)?, WriteOutcome::Skipped);
    assert_eq!(fs::read_to_string(&to)?, "old");
    Ok(())
}

#[test]
fn replace_swaps_the_content_atomically() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("src.txt");
    let to = root.path().join("dst.txt");
    fs::write(&from, "new")?;
    fs::write(&to, "old")?;

    let outcome = Fs::new().run(Copy::new(&from, &to).overwrite(Overwrite::Replace))?;

    assert_eq!(outcome, WriteOutcome::Replaced { backup: None });
    assert_eq!(fs::read_to_string(&to)?, "new");
    assert_eq!(fs::read_dir(root.path())?.count(), 2, "no temp file left");
    Ok(())
}

#[test]
fn backup_keeps_the_old_target_and_reports_where() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("src.txt");
    let to = root.path().join("dst.txt");
    let bak = root.path().join("dst.txt.bak");
    fs::write(&from, "new")?;
    fs::write(&to, "old")?;
    let op = Copy::new(&from, &to).overwrite(Overwrite::Backup(Backup::suffix(".bak")));

    let plan = Fs::new().plan(&op)?;
    assert_eq!(
        plan.steps(),
        &[
            Step::CopyFile {
                from: to.clone(),
                to: bak.clone(),
                replace: false,
            },
            Step::CopyFile {
                from: from.clone(),
                to: to.clone(),
                replace: true,
            },
        ]
    );

    assert_eq!(
        Fs::new().run(op)?,
        WriteOutcome::Replaced {
            backup: Some(bak.clone())
        }
    );
    assert_eq!(fs::read_to_string(&to)?, "new");
    assert_eq!(fs::read_to_string(&bak)?, "old");
    assert_eq!(fs::read_to_string(&from)?, "new");
    Ok(())
}

#[test]
fn a_missing_source_is_an_error_even_with_skip() -> TestResult {
    let root = tempfile::tempdir()?;
    let to = root.path().join("dst.txt");
    fs::write(&to, "old")?;

    let error = Fs::new()
        .plan(&Copy::new(root.path().join("missing"), &to).overwrite(Overwrite::Skip))
        .err()
        .ok_or("expected an error")?;

    assert_eq!(error.kind(), Some(io::ErrorKind::NotFound));
    Ok(())
}

#[test]
fn a_directory_source_is_not_a_file() -> TestResult {
    let root = tempfile::tempdir()?;

    let error = Fs::new()
        .plan(&Copy::new(root.path(), root.path().join("dst")))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::NotAFile(_)));
    Ok(())
}

#[test]
fn a_directory_in_the_way_is_not_a_file() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("src.txt");
    let to = root.path().join("d");
    fs::write(&from, "x")?;
    fs::create_dir(&to)?;

    let error = Fs::new()
        .plan(&Copy::new(&from, &to).overwrite(Overwrite::Replace))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::NotAFile(_)));
    Ok(())
}

#[test]
fn copying_a_file_onto_itself_is_refused_and_keeps_it() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");
    fs::write(&path, "data")?;

    for overwrite in [
        Overwrite::Replace,
        Overwrite::Backup(Backup::suffix(".bak")),
    ] {
        let error = Fs::new()
            .plan(&Copy::new(&path, &path).overwrite(overwrite))
            .err()
            .ok_or("expected an error")?;
        assert!(matches!(error, FsError::Invalid { .. }));
    }
    assert_eq!(fs::read_to_string(&path)?, "data");
    Ok(())
}

#[test]
fn a_backup_that_would_overwrite_the_source_is_refused() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("f.txt.bak");
    let to = root.path().join("f.txt");
    fs::write(&from, "source")?;
    fs::write(&to, "old")?;

    let error = Fs::new()
        .plan(&Copy::new(&from, &to).overwrite(Overwrite::Backup(Backup::suffix(".bak"))))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::Invalid { .. }));
    assert_eq!(fs::read_to_string(&from)?, "source");
    assert_eq!(fs::read_to_string(&to)?, "old");
    Ok(())
}

#[test]
fn a_target_that_appears_after_planning_is_not_overwritten() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("src.txt");
    let to = root.path().join("dst.txt");
    fs::write(&from, "new")?;
    let fs_ = Fs::new();

    let plan = fs_.plan(&Copy::new(&from, &to))?;
    fs::write(&to, "someone else")?;
    let error = fs_.execute(&plan).err().ok_or("expected an error")?;

    assert!(matches!(error.root(), FsError::AlreadyExists(_)));
    assert_eq!(fs::read_to_string(&to)?, "someone else");
    Ok(())
}

#[test]
fn dry_run_reports_the_outcome_and_changes_nothing() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("src.txt");
    let to = root.path().join("a").join("dst.txt");
    fs::write(&from, "data")?;

    let outcome = Fs::new().dry_run().run(Copy::new(&from, &to))?;

    assert_eq!(outcome, WriteOutcome::Created);
    assert!(!root.path().join("a").exists());
    Ok(())
}
