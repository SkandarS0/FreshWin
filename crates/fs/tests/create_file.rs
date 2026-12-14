use std::fs;

use fwin_fs::{Backup, CreateFile, Fs, FsError, Overwrite, Step, WriteOutcome};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn a_new_file_plans_missing_parents_then_a_create_new_write() -> TestResult {
    let root = tempfile::tempdir()?;
    let a = root.path().join("a");
    let b = a.join("b");
    let path = b.join("f.txt");

    let plan = Fs::new().plan(&CreateFile::new(&path).content("hi"))?;

    assert_eq!(
        plan.steps(),
        &[
            Step::CreateDir { path: a },
            Step::CreateDir { path: b },
            Step::WriteFile {
                path,
                content: "hi".into(),
                replace: false,
            },
        ]
    );
    Ok(())
}

#[test]
fn parents_false_plans_only_the_write() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("missing").join("f.txt");

    let plan = Fs::new().plan(&CreateFile::new(&path).parents(false))?;

    assert_eq!(plan.len(), 1);
    let error = Fs::new().execute(&plan).err().ok_or("expected an error")?;
    assert!(!path.exists());
    assert!(matches!(error.root(), FsError::Io { .. }));
    Ok(())
}

#[test]
fn run_creates_the_file_with_its_content() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("a").join("f.txt");

    let outcome = Fs::new().run(CreateFile::new(&path).content("hi"))?;

    assert_eq!(outcome, WriteOutcome::Created);
    assert_eq!(fs::read_to_string(&path)?, "hi");
    Ok(())
}

#[test]
fn no_content_creates_an_empty_file() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f");

    Fs::new().run(CreateFile::new(&path))?;

    assert_eq!(fs::read(&path)?, b"");
    Ok(())
}

#[test]
fn an_existing_file_fails_by_default_and_is_untouched() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");
    fs::write(&path, "old")?;

    let error = Fs::new()
        .run(CreateFile::new(&path).content("new"))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::AlreadyExists(_)));
    assert_eq!(fs::read_to_string(&path)?, "old");
    Ok(())
}

#[test]
fn skip_plans_nothing_and_reports_skipped() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");
    fs::write(&path, "old")?;
    let op = CreateFile::new(&path)
        .content("new")
        .overwrite(Overwrite::Skip);

    assert!(Fs::new().plan(&op)?.is_empty());
    assert_eq!(Fs::new().run(op)?, WriteOutcome::Skipped);
    assert_eq!(fs::read_to_string(&path)?, "old");
    Ok(())
}

#[test]
fn skip_still_creates_a_missing_file() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");

    let outcome = Fs::new().run(
        CreateFile::new(&path)
            .content("new")
            .overwrite(Overwrite::Skip),
    )?;

    assert_eq!(outcome, WriteOutcome::Created);
    assert_eq!(fs::read_to_string(&path)?, "new");
    Ok(())
}

#[test]
fn replace_plans_an_atomic_write_and_reports_replaced() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");
    fs::write(&path, "old")?;
    let op = CreateFile::new(&path)
        .content("new")
        .overwrite(Overwrite::Replace);

    let plan = Fs::new().plan(&op)?;
    assert_eq!(
        plan.steps(),
        &[Step::WriteFile {
            path: path.clone(),
            content: "new".into(),
            replace: true,
        }]
    );

    assert_eq!(Fs::new().run(op)?, WriteOutcome::Replaced { backup: None });
    assert_eq!(fs::read_to_string(&path)?, "new");
    assert_eq!(fs::read_dir(root.path())?.count(), 1, "no temp file left");
    Ok(())
}

#[test]
fn replace_creates_a_missing_file() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");

    let outcome = Fs::new().run(CreateFile::new(&path).overwrite(Overwrite::Replace))?;

    assert_eq!(outcome, WriteOutcome::Created);
    Ok(())
}

#[test]
fn a_directory_in_the_way_is_not_a_file() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("d");
    fs::create_dir(&path)?;

    for overwrite in [Overwrite::Fail, Overwrite::Skip, Overwrite::Replace] {
        let error = Fs::new()
            .plan(&CreateFile::new(&path).overwrite(overwrite.clone()))
            .err()
            .ok_or("expected an error")?;
        assert!(matches!(error, FsError::NotAFile(_)), "{overwrite:?}");
    }
    Ok(())
}

#[test]
fn a_file_where_a_parent_should_be_is_not_a_directory() -> TestResult {
    let root = tempfile::tempdir()?;
    let blocker = root.path().join("blocker");
    fs::write(&blocker, "x")?;
    let path = blocker.join("sub").join("f.txt");

    let error = Fs::new()
        .plan(&CreateFile::new(&path))
        .err()
        .ok_or("expected an error")?;

    assert!(
        matches!(&error, FsError::NotADirectory(p) if *p == blocker),
        "{error}"
    );
    Ok(())
}

#[test]
fn dry_run_reports_the_outcome_and_changes_nothing() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("a").join("f.txt");

    let outcome = Fs::new()
        .dry_run()
        .run(CreateFile::new(&path).content("hi"))?;

    assert_eq!(outcome, WriteOutcome::Created);
    assert!(!root.path().join("a").exists());
    Ok(())
}

#[test]
fn a_file_that_appears_after_planning_is_not_overwritten() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");
    let fs_ = Fs::new();

    let plan = fs_.plan(&CreateFile::new(&path).content("new"))?;
    fs::write(&path, "someone else")?;
    let error = fs_.execute(&plan).err().ok_or("expected an error")?;

    assert!(matches!(error.root(), FsError::AlreadyExists(_)));
    assert_eq!(fs::read_to_string(&path)?, "someone else");
    Ok(())
}
#[test]
fn backup_plans_a_copy_aside_then_an_atomic_replace() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");
    let bak = root.path().join("f.txt.bak");
    fs::write(&path, "old")?;
    let op = CreateFile::new(&path)
        .content("new")
        .overwrite(Overwrite::Backup(Backup::suffix(".bak")));

    let plan = Fs::new().plan(&op)?;

    assert_eq!(
        plan.steps(),
        &[
            Step::CopyFile {
                from: path.clone(),
                to: bak.clone(),
                replace: false,
            },
            Step::WriteFile {
                path: path.clone(),
                content: "new".into(),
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
    assert_eq!(fs::read_to_string(&path)?, "new");
    assert_eq!(fs::read_to_string(&bak)?, "old");
    assert_eq!(fs::read_dir(root.path())?.count(), 2, "no temp file left");
    Ok(())
}

#[test]
fn an_older_backup_is_replaced() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");
    let bak = root.path().join("f.txt.bak");
    fs::write(&path, "v2")?;
    fs::write(&bak, "v1")?;

    Fs::new().run(
        CreateFile::new(&path)
            .content("v3")
            .overwrite(Overwrite::Backup(Backup::suffix(".bak"))),
    )?;

    assert_eq!(fs::read_to_string(&bak)?, "v2");
    assert_eq!(fs::read_to_string(&path)?, "v3");
    Ok(())
}

#[test]
fn backup_of_a_missing_file_just_creates_it() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");

    let outcome = Fs::new().run(
        CreateFile::new(&path)
            .content("new")
            .overwrite(Overwrite::Backup(Backup::suffix(".bak"))),
    )?;

    assert_eq!(outcome, WriteOutcome::Created);
    assert!(!root.path().join("f.txt.bak").exists());
    Ok(())
}

#[test]
fn a_directory_at_the_backup_path_is_an_error_and_nothing_changes() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");
    fs::write(&path, "old")?;
    fs::create_dir(root.path().join("f.txt.bak"))?;

    let error = Fs::new()
        .run(
            CreateFile::new(&path)
                .content("new")
                .overwrite(Overwrite::Backup(Backup::suffix(".bak"))),
        )
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::NotAFile(_)));
    assert_eq!(fs::read_to_string(&path)?, "old");
    Ok(())
}

#[test]
fn an_invalid_backup_suffix_is_rejected_when_planning() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");
    fs::write(&path, "old")?;

    for suffix in ["", "/x"] {
        let error = Fs::new()
            .plan(&CreateFile::new(&path).overwrite(Overwrite::Backup(Backup::suffix(suffix))))
            .err()
            .ok_or("expected an error")?;
        assert!(matches!(error, FsError::Invalid { .. }), "{suffix:?}");
    }
    assert_eq!(fs::read_to_string(&path)?, "old");
    Ok(())
}

#[test]
fn dry_run_reports_the_backup_and_changes_nothing() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");
    let bak = root.path().join("f.txt.bak");
    fs::write(&path, "old")?;

    let outcome = Fs::new().dry_run().run(
        CreateFile::new(&path)
            .content("new")
            .overwrite(Overwrite::Backup(Backup::suffix(".bak"))),
    )?;

    assert_eq!(
        outcome,
        WriteOutcome::Replaced {
            backup: Some(bak.clone())
        }
    );
    assert!(!bak.exists());
    assert_eq!(fs::read_to_string(&path)?, "old");
    Ok(())
}
