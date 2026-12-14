use std::{fs, io};

use fwin_fs::{Backup, Fs, FsError, Move, Overwrite, Step, WriteOutcome};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn a_file_moves_and_the_source_is_gone() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("a.txt");
    let to = root.path().join("sub").join("b.txt");
    fs::write(&from, "data")?;

    let plan = Fs::new().plan(&Move::new(&from, &to))?;
    assert_eq!(
        plan.steps(),
        &[
            Step::CreateDir {
                path: root.path().join("sub")
            },
            Step::Rename {
                from: from.clone(),
                to: to.clone(),
                replace: false
            },
        ]
    );

    assert_eq!(Fs::new().run(Move::new(&from, &to))?, WriteOutcome::Created);
    assert_eq!(fs::read_to_string(&to)?, "data");
    assert!(!from.exists());
    Ok(())
}

#[test]
fn an_existing_target_fails_by_default_and_both_files_stay() -> TestResult {
    let root = tempfile::tempdir()?;
    let (from, to) = (root.path().join("a"), root.path().join("b"));
    fs::write(&from, "new")?;
    fs::write(&to, "old")?;

    let error = Fs::new()
        .run(Move::new(&from, &to))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::AlreadyExists(_)));
    assert_eq!(fs::read_to_string(&from)?, "new");
    assert_eq!(fs::read_to_string(&to)?, "old");
    Ok(())
}

#[test]
fn skip_leaves_both_files_where_they_are() -> TestResult {
    let root = tempfile::tempdir()?;
    let (from, to) = (root.path().join("a"), root.path().join("b"));
    fs::write(&from, "new")?;
    fs::write(&to, "old")?;

    let outcome = Fs::new().run(Move::new(&from, &to).overwrite(Overwrite::Skip))?;

    assert_eq!(outcome, WriteOutcome::Skipped);
    assert!(from.exists());
    assert_eq!(fs::read_to_string(&to)?, "old");
    Ok(())
}

#[test]
fn replace_overwrites_the_target_and_removes_the_source() -> TestResult {
    let root = tempfile::tempdir()?;
    let (from, to) = (root.path().join("a"), root.path().join("b"));
    fs::write(&from, "new")?;
    fs::write(&to, "old")?;

    let outcome = Fs::new().run(Move::new(&from, &to).overwrite(Overwrite::Replace))?;

    assert_eq!(outcome, WriteOutcome::Replaced { backup: None });
    assert_eq!(fs::read_to_string(&to)?, "new");
    assert!(!from.exists());
    Ok(())
}

#[test]
fn backup_keeps_the_old_target_aside() -> TestResult {
    let root = tempfile::tempdir()?;
    let (from, to) = (root.path().join("a"), root.path().join("b"));
    let bak = root.path().join("b.bak");
    fs::write(&from, "new")?;
    fs::write(&to, "old")?;
    let op = Move::new(&from, &to).overwrite(Overwrite::Backup(Backup::suffix(".bak")));

    let plan = Fs::new().plan(&op)?;
    assert_eq!(
        plan.steps(),
        &[
            Step::CopyFile {
                from: to.clone(),
                to: bak.clone(),
                replace: false
            },
            Step::Rename {
                from: from.clone(),
                to: to.clone(),
                replace: true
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
    assert!(!from.exists());
    Ok(())
}

#[test]
fn a_directory_moves_with_its_content() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("d");
    let to = root.path().join("x").join("e");
    fs::create_dir_all(from.join("inner"))?;
    fs::write(from.join("inner").join("f"), "data")?;

    Fs::new().run(Move::new(&from, &to))?;

    assert_eq!(fs::read_to_string(to.join("inner").join("f"))?, "data");
    assert!(!from.exists());
    Ok(())
}

#[test]
fn an_existing_directory_target_is_never_replaced() -> TestResult {
    let root = tempfile::tempdir()?;
    let (from, to) = (root.path().join("d"), root.path().join("e"));
    fs::create_dir(&from)?;
    fs::create_dir(&to)?;
    fs::write(to.join("keep"), "precious")?;

    assert!(matches!(
        Fs::new().plan(&Move::new(&from, &to)),
        Err(FsError::AlreadyExists(_))
    ));
    for overwrite in [
        Overwrite::Replace,
        Overwrite::Backup(Backup::suffix(".bak")),
    ] {
        assert!(matches!(
            Fs::new().plan(&Move::new(&from, &to).overwrite(overwrite)),
            Err(FsError::Invalid { .. })
        ));
    }
    assert!(
        Fs::new()
            .plan(&Move::new(&from, &to).overwrite(Overwrite::Skip))?
            .is_empty()
    );
    assert_eq!(fs::read_to_string(to.join("keep"))?, "precious");
    Ok(())
}

#[test]
fn a_directory_cannot_move_into_itself() -> TestResult {
    let root = tempfile::tempdir()?;
    let from = root.path().join("d");
    fs::create_dir(&from)?;

    let error = Fs::new()
        .plan(&Move::new(&from, from.join("inside")))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::Invalid { .. }));
    Ok(())
}

#[test]
fn a_missing_source_is_an_error() -> TestResult {
    let root = tempfile::tempdir()?;

    let error = Fs::new()
        .plan(&Move::new(root.path().join("nope"), root.path().join("to")))
        .err()
        .ok_or("expected an error")?;

    assert_eq!(error.kind(), Some(io::ErrorKind::NotFound));
    Ok(())
}

#[test]
fn moving_a_file_onto_itself_is_refused_and_keeps_it() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f");
    fs::write(&path, "data")?;

    let error = Fs::new()
        .plan(&Move::new(&path, &path).overwrite(Overwrite::Replace))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::Invalid { .. }));
    assert_eq!(fs::read_to_string(&path)?, "data");
    Ok(())
}

#[test]
fn a_target_that_appears_after_planning_is_not_overwritten() -> TestResult {
    let root = tempfile::tempdir()?;
    let (from, to) = (root.path().join("a"), root.path().join("b"));
    fs::write(&from, "new")?;
    let fs_ = Fs::new();

    let plan = fs_.plan(&Move::new(&from, &to))?;
    fs::write(&to, "someone else")?;
    let error = fs_.execute(&plan).err().ok_or("expected an error")?;

    assert!(matches!(error.root(), FsError::AlreadyExists(_)));
    assert_eq!(fs::read_to_string(&to)?, "someone else");
    assert_eq!(fs::read_to_string(&from)?, "new");
    Ok(())
}

#[test]
fn a_source_that_vanishes_after_planning_is_an_error() -> TestResult {
    let root = tempfile::tempdir()?;
    let (from, to) = (root.path().join("a"), root.path().join("b"));
    fs::write(&from, "x")?;
    let fs_ = Fs::new();

    let plan = fs_.plan(&Move::new(&from, &to))?;
    fs::remove_file(&from)?;
    let error = fs_.execute(&plan).err().ok_or("expected an error")?;

    assert_eq!(error.kind(), Some(io::ErrorKind::NotFound));
    assert!(!to.exists());
    Ok(())
}

#[test]
fn dry_run_moves_nothing() -> TestResult {
    let root = tempfile::tempdir()?;
    let (from, to) = (root.path().join("a"), root.path().join("sub").join("b"));
    fs::write(&from, "x")?;

    let outcome = Fs::new().dry_run().run(Move::new(&from, &to))?;

    assert_eq!(outcome, WriteOutcome::Created);
    assert!(from.exists());
    assert!(!root.path().join("sub").exists());
    Ok(())
}

#[test]
fn scope_covers_both_ends_of_a_move() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;
    let outside = root.path().join("outside.txt");
    fs::write(&outside, "x")?;
    let fs_ = Fs::scoped(&home)?;

    // Moving a file out of the scope removes it from inside: refused.
    let error = fs_
        .plan(&Move::new(&outside, home.join("in.txt")))
        .err()
        .ok_or("expected an error")?;
    assert!(matches!(error, FsError::OutsideScope { .. }));

    // So is moving a file out of the scope.
    let inside = home.join("a.txt");
    fs::write(&inside, "x")?;
    let error = fs_
        .plan(&Move::new(&inside, root.path().join("out.txt")))
        .err()
        .ok_or("expected an error")?;
    assert!(matches!(error, FsError::OutsideScope { .. }));
    assert!(inside.exists() && outside.exists());

    // Inside to inside is fine.
    fs_.run(Move::new(&inside, home.join("b.txt")))?;
    assert!(home.join("b.txt").exists());
    Ok(())
}
