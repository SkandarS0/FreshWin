use std::{
    fs,
    sync::atomic::{AtomicU32, Ordering},
};

use fwin_project_layout::{Dir, File, Layout};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn temp_dir() -> Result<std::path::PathBuf, std::io::Error> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "fwin-derive-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[derive(Layout)]
#[layout(rename_all = "kebab-case")]
struct Src {
    #[layout(name = "main.rs", content = "fn main() {}\n")]
    main: File,
    extra_dir: Dir,
}

#[derive(Layout)]
struct Project {
    #[layout(name = "Cargo.toml", content = "[package]\n")]
    manifest: File,
    #[layout(empty)]
    marker: File,
    notes: File,
    src: Dir<Src>,
}

#[test]
fn creates_seeded_files_and_skips_the_rest() -> TestResult {
    let root = temp_dir()?;
    let project = Project::at(root.clone());

    project.create_all()?;

    assert_eq!(fs::read_to_string(root.join("Cargo.toml"))?, "[package]\n");
    assert_eq!(fs::read_to_string(root.join("marker"))?, "");
    assert!(!project.notes.exists(), "unseeded files are not written");
    assert_eq!(
        fs::read_to_string(root.join("src").join("main.rs"))?,
        "fn main() {}\n"
    );
    assert!(root.join("src").join("extra-dir").is_dir());
    fs::remove_dir_all(root)?;
    Ok(())
}

mod renamed {
    use fwin_project_layout as flayout;

    #[derive(flayout::Layout)]
    #[layout(crate = "flayout")]
    pub struct Renamed {
        pub a: flayout::File,
    }
}

#[test]
fn crate_attribute_supports_a_renamed_crate() {
    let root = std::env::temp_dir().join("fwin-derive-renamed-unused");
    let layout = renamed::Renamed::at(root.clone());
    assert_eq!(layout.a.path(), root.join("a"));
}
