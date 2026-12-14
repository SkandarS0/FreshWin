use std::{fs, io};

use fwin_fs::{Fs, FsError, Plan, Remove, RemoveOutcome, Step};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn removes_a_file() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("f.txt");
    fs::write(&path, "x")?;

    let outcome = Fs::new().run(Remove::file(&path))?;

    assert_eq!(outcome, RemoveOutcome::Removed { files: 1, dirs: 0 });
    assert!(!path.exists());
    Ok(())
}

#[test]
fn removes_a_tree_and_counts_it() -> TestResult {
    let root = tempfile::tempdir()?;
    let tree = root.path().join("t");
    fs::create_dir_all(tree.join("b"))?;
    fs::write(tree.join("b").join("f1"), "1")?;
    fs::write(tree.join("f2"), "2")?;

    let plan = Fs::new().plan(&Remove::tree(&tree))?;
    assert_eq!(plan.steps(), &[Step::RemoveTree { path: tree.clone() }]);

    let outcome = Fs::new().run(Remove::tree(&tree))?;

    assert_eq!(outcome, RemoveOutcome::Removed { files: 2, dirs: 2 });
    assert!(!tree.exists());
    assert!(root.path().exists());
    Ok(())
}

#[test]
fn read_only_files_are_removed() -> TestResult {
    let root = tempfile::tempdir()?;
    let tree = root.path().join("t");
    fs::create_dir(&tree)?;
    let file = tree.join("locked.txt");
    fs::write(&file, "x")?;
    let mut permissions = fs::metadata(&file)?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&file, permissions)?;

    Fs::new().run(Remove::tree(&tree))?;
    assert!(!tree.exists());

    let single = root.path().join("single.txt");
    fs::write(&single, "x")?;
    let mut permissions = fs::metadata(&single)?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&single, permissions)?;

    Fs::new().run(Remove::file(&single))?;
    assert!(!single.exists());
    Ok(())
}

#[test]
fn a_missing_path_is_an_error_unless_missing_ok() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("nope");

    let error = Fs::new()
        .run(Remove::tree(&path))
        .err()
        .ok_or("expected an error")?;
    assert_eq!(error.kind(), Some(io::ErrorKind::NotFound));

    let plan = Fs::new().plan(&Remove::tree(&path).missing_ok(true))?;
    assert!(plan.is_empty());
    assert_eq!(
        Fs::new().run(Remove::file(&path).missing_ok(true))?,
        RemoveOutcome::Missing
    );
    Ok(())
}

#[test]
fn file_refuses_a_directory_and_tree_refuses_a_file() -> TestResult {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("d");
    let file = root.path().join("f");
    fs::create_dir(&dir)?;
    fs::write(&file, "x")?;

    assert!(matches!(
        Fs::new().plan(&Remove::file(&dir)),
        Err(FsError::NotAFile(_))
    ));
    assert!(matches!(
        Fs::new().plan(&Remove::tree(&file)),
        Err(FsError::NotADirectory(_))
    ));
    assert!(dir.is_dir() && file.is_file());
    Ok(())
}

#[test]
fn a_path_without_a_name_is_refused() -> TestResult {
    let temp = std::env::temp_dir();
    let drive_root = temp.ancestors().last().ok_or("no root")?;

    let error = Fs::new()
        .plan(&Remove::tree(drive_root))
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::Invalid { .. }));
    Ok(())
}

#[test]
fn a_file_replaced_by_a_directory_after_planning_is_left_alone() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("x");
    fs::write(&path, "file")?;
    let fs_ = Fs::new();

    let plan = fs_.plan(&Remove::file(&path))?;
    fs::remove_file(&path)?;
    fs::create_dir(&path)?;
    fs::write(path.join("keep"), "precious")?;
    let error = fs_.execute(&plan).err().ok_or("expected an error")?;

    assert!(matches!(error.root(), FsError::NotAFile(_)));
    assert_eq!(fs::read_to_string(path.join("keep"))?, "precious");
    Ok(())
}

#[test]
fn something_removed_after_planning_counts_as_done() -> TestResult {
    let root = tempfile::tempdir()?;
    let path = root.path().join("x");
    fs::write(&path, "x")?;
    let fs_ = Fs::new();

    let plan = fs_.plan(&Remove::file(&path))?;
    fs::remove_file(&path)?;

    let report = fs_.execute(&plan)?;
    assert_eq!(report.steps_done, 1);
    assert_eq!(report.removed_files, 0);
    Ok(())
}

#[test]
fn dry_run_removes_nothing() -> TestResult {
    let root = tempfile::tempdir()?;
    let tree = root.path().join("t");
    fs::create_dir(&tree)?;
    fs::write(tree.join("f"), "x")?;

    let outcome = Fs::new().dry_run().run(Remove::tree(&tree))?;

    assert_eq!(outcome, RemoveOutcome::Removed { files: 0, dirs: 0 });
    assert!(tree.join("f").exists());
    Ok(())
}

#[test]
fn scope_allows_removing_inside_and_refuses_outside_and_its_own_root() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    let inside = home.join("Temp");
    let outside = root.path().join("outside");
    fs::create_dir_all(&inside)?;
    fs::create_dir(&outside)?;
    let fs_ = Fs::scoped(&home)?;

    fs_.run(Remove::tree(&inside))?;
    assert!(!inside.exists());

    let error = fs_
        .plan(&Remove::tree(&outside))
        .err()
        .ok_or("expected an error")?;
    assert!(matches!(error, FsError::OutsideScope { .. }));

    let error = fs_
        .plan(&Remove::tree(&home))
        .err()
        .ok_or("expected an error")?;
    assert!(matches!(error, FsError::Invalid { .. }));
    assert!(outside.is_dir() && home.is_dir());
    Ok(())
}

#[test]
fn a_removal_outside_the_scope_stops_the_whole_plan() -> TestResult {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    let victim = root.path().join("victim");
    fs::create_dir(&home)?;
    fs::create_dir(&victim)?;
    let made = home.join("made");
    let plan = Plan::from(vec![
        Step::CreateDir { path: made.clone() },
        Step::RemoveTree {
            path: victim.clone(),
        },
    ]);

    let error = Fs::scoped(&home)?
        .execute(&plan)
        .err()
        .ok_or("expected an error")?;

    assert!(matches!(error, FsError::OutsideScope { .. }));
    assert!(!made.exists() && victim.is_dir());
    Ok(())
}

#[cfg(windows)]
mod links {
    use super::*;

    /// A directory symlink, or `None` when the OS does not allow creating one.
    fn dir_link(target: &std::path::Path, link: &std::path::Path) -> Option<()> {
        std::os::windows::fs::symlink_dir(target, link).ok()
    }

    #[test]
    fn a_tree_removal_never_enters_a_link() -> TestResult {
        let root = tempfile::tempdir()?;
        let outside = root.path().join("outside");
        let tree = root.path().join("t");
        fs::create_dir(&outside)?;
        fs::write(outside.join("precious.txt"), "keep")?;
        fs::create_dir(&tree)?;
        if dir_link(&outside, &tree.join("link")).is_none() {
            eprintln!("skipped: creating symlinks needs developer mode or elevation");
            return Ok(());
        }

        Fs::new().run(Remove::tree(&tree))?;

        assert!(!tree.exists());
        assert_eq!(fs::read_to_string(outside.join("precious.txt"))?, "keep");
        Ok(())
    }

    #[test]
    fn removing_a_link_removes_only_the_link() -> TestResult {
        let root = tempfile::tempdir()?;
        let outside = root.path().join("outside");
        let link = root.path().join("link");
        fs::create_dir(&outside)?;
        fs::write(outside.join("precious.txt"), "keep")?;
        if dir_link(&outside, &link).is_none() {
            eprintln!("skipped: creating symlinks needs developer mode or elevation");
            return Ok(());
        }

        // `tree` on a link plans a plain link removal.
        let plan = Fs::new().plan(&Remove::tree(&link))?;
        assert_eq!(plan.steps(), &[Step::RemoveFile { path: link.clone() }]);
        Fs::new().run(Remove::tree(&link))?;

        assert!(!link.exists());
        assert_eq!(fs::read_to_string(outside.join("precious.txt"))?, "keep");
        Ok(())
    }

    #[test]
    fn a_link_in_the_scope_can_be_removed_even_if_it_points_outside() -> TestResult {
        let root = tempfile::tempdir()?;
        let home = root.path().join("home");
        let outside = root.path().join("outside");
        fs::create_dir(&home)?;
        fs::create_dir(&outside)?;
        let link = home.join("link");
        if dir_link(&outside, &link).is_none() {
            eprintln!("skipped: creating symlinks needs developer mode or elevation");
            return Ok(());
        }

        Fs::scoped(&home)?.run(Remove::file(&link))?;

        assert!(!link.exists());
        assert!(outside.is_dir());
        Ok(())
    }
}
