use std::path::PathBuf;

use fwin_project_layout::{Dir, Entry, File, Layout};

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
fn entries_are_ordered_and_unseeded_files_are_omitted() {
    let root = PathBuf::from("layout-root");
    let project = Project::at(root.clone());

    assert_eq!(
        project.entries(),
        vec![
            Entry::Dir(root.clone()),
            Entry::File {
                path: root.join("Cargo.toml"),
                content: "[package]\n",
            },
            Entry::File {
                path: root.join("marker"),
                content: "",
            },
            Entry::Dir(root.join("src")),
            Entry::File {
                path: root.join("src").join("main.rs"),
                content: "fn main() {}\n",
            },
            Entry::Dir(root.join("src").join("extra-dir")),
        ]
    );
    assert!(!project.notes.exists(), "unseeded files are only tracked");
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
