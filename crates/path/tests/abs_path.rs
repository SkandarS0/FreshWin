#![cfg(windows)]
#![allow(clippy::disallowed_methods)]

use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use fwin_path::{AbsPath, NameError, PathError};

#[test]
fn normalizes_absolute_drive_path() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"C:\a\b")?;
    assert_eq!(path.as_path(), Path::new(r"\\?\C:\a\b"));
    assert_eq!(path.to_string(), r"C:\a\b");
    assert!(!path.to_string().starts_with(r"\\?\"));
    Ok(())
}

#[test]
fn normalizes_slashes_repeated_separators_and_dot() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new("c:/a//b/.")?;
    assert_eq!(path.as_path(), Path::new(r"\\?\C:\a\b"));
    Ok(())
}

#[test]
fn normalizes_relative_parent_components() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"a\..\b")?;
    let expected = AbsPath::new(std::env::current_dir()?.join("b"))?;
    assert_eq!(path, expected);
    Ok(())
}

#[test]
fn rebuilds_unc_paths() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"\\srv\sh\x")?;
    assert_eq!(path.as_path(), Path::new(r"\\?\UNC\srv\sh\x"));
    assert_eq!(path.to_string(), r"\\srv\sh\x");
    assert!(!path.to_string().starts_with(r"\\?\"));
    Ok(())
}

#[test]
fn accepts_normalized_verbatim_disk_paths() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"\\?\C:\a\b")?;
    assert_eq!(path.as_path(), Path::new(r"\\?\C:\a\b"));
    assert_eq!(AbsPath::new(path.as_path())?, path);
    Ok(())
}

#[test]
fn simplifies_an_equivalent_short_disk_path() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"C:\a")?;
    assert_eq!(path.simplified(), Path::new(r"C:\a"));
    Ok(())
}

#[test]
fn accepts_verbatim_names_ending_in_dot_or_space() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"\\?\C:\a\name. ")?;
    assert_eq!(path.as_path(), Path::new(r"\\?\C:\a\name. "));
    Ok(())
}

#[test]
fn drive_root_has_a_trailing_separator() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"C:\")?;
    assert_eq!(path.as_path(), Path::new(r"\\?\C:\"));
    assert!(path.is_root());
    assert!(path.file_name().is_none());
    assert!(path.parent().is_none());
    Ok(())
}

#[test]
fn rejects_invalid_characters_inside_components() -> Result<(), Box<dyn std::error::Error>> {
    for path in [r"C:\a\b:stream", r"C:\a\x*"] {
        assert!(matches!(
            AbsPath::new(path),
            Err(PathError::InvalidComponent { .. })
        ));
    }
    Ok(())
}

#[test]
fn rejects_empty_paths() {
    assert!(matches!(AbsPath::new(""), Err(PathError::Empty)));
}

#[test]
fn rejects_device_namespaces() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"\\.\PhysicalDrive0");
    assert!(matches!(path, Err(PathError::DeviceNamespace(_))));

    let reserved = AbsPath::new("nul");
    assert!(matches!(reserved, Err(PathError::DeviceNamespace(_))));

    let reserved_component = AbsPath::new(r"C:\dir\nul.txt");
    assert!(
        matches!(
            &reserved_component,
            Ok(_) | Err(PathError::DeviceNamespace(_))
        ),
        "observed result: {reserved_component:?}"
    );
    Ok(())
}

#[test]
fn accepts_verbatim_reserved_names_and_formats_them_without_prefix()
-> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"\\?\C:\dir\nul.txt")?;
    assert_eq!(path.to_string(), r"C:\dir\nul.txt");
    assert!(!path.to_string().starts_with(r"\\?\"));
    Ok(())
}

#[test]
fn rejects_unsupported_verbatim_prefixes() {
    assert!(matches!(
        AbsPath::new(r"\\?\Volume{00000000-0000-0000-0000-000000000000}\x"),
        Err(PathError::UnsupportedPrefix(_))
    ));
}

#[test]
fn rejects_dot_components_in_verbatim_paths() {
    assert!(matches!(
        AbsPath::new(r"\\?\C:\a\..\b"),
        Err(PathError::NotNormalized(_))
    ));
    assert!(matches!(
        AbsPath::new(r"\\?\C:\a\.\b"),
        Err(PathError::NotNormalized(_))
    ));
}

#[test]
fn rejects_verbatim_unc_paths_without_a_share() {
    assert!(matches!(
        AbsPath::new(r"\\?\UNC\server"),
        Err(PathError::UnsupportedPrefix(_))
    ));
}

#[test]
fn exact_equality_hashing_and_case_insensitive_comparison() -> Result<(), Box<dyn std::error::Error>>
{
    let upper = AbsPath::new(r"C:\A")?;
    let lower = AbsPath::new(r"C:\a")?;
    assert_ne!(upper, lower);
    assert!(upper.eq_ignore_case(&lower));

    let clone = upper.clone();
    assert_eq!(upper, clone);
    assert_eq!(hash(&upper), hash(&clone));

    let sharp_s = AbsPath::new("C:\\straße")?;
    let expanded = AbsPath::new("C:\\STRASSE")?;
    assert!(!sharp_s.eq_ignore_case(&expanded));
    Ok(())
}

#[test]
fn case_insensitive_prefix_comparison_is_component_aware() -> Result<(), Box<dyn std::error::Error>>
{
    let base = AbsPath::new(r"C:\home")?;
    assert!(AbsPath::new(r"c:\HOME\user")?.starts_with_ignore_case(&base));
    assert!(!AbsPath::new(r"C:\home-evil")?.starts_with_ignore_case(&base));
    Ok(())
}

#[test]
fn parent_and_ancestor_order_reach_drive_root() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"C:\a\b")?;
    let mut parent = path.clone();
    let mut parents = Vec::new();
    while let Some(next) = parent.parent() {
        parents.push(next.clone());
        parent = next;
    }
    assert_eq!(parents, [AbsPath::new(r"C:\a")?, AbsPath::new(r"C:\")?]);
    assert_eq!(
        path.ancestors()
            .map(|ancestor| ancestor.to_string())
            .collect::<Vec<_>>(),
        [r"C:\a\b", r"C:\a", r"C:\"]
    );
    Ok(())
}

#[test]
fn joins_relative_paths_and_stops_at_the_root() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"C:\a\b")?.join(r"..\..\..\x")?;
    assert_eq!(path, AbsPath::new(r"C:\x")?);
    Ok(())
}

#[test]
fn rejects_absolute_paths_in_join() -> Result<(), Box<dyn std::error::Error>> {
    assert!(matches!(
        AbsPath::new(r"C:\a")?.join(r"D:\b"),
        Err(PathError::NotRelative(_))
    ));
    Ok(())
}

#[test]
fn rejects_forbidden_characters_in_join() -> Result<(), Box<dyn std::error::Error>> {
    assert!(matches!(
        AbsPath::new(r"C:\a")?.join("bad:name"),
        Err(PathError::InvalidComponent { .. })
    ));
    Ok(())
}

#[test]
fn rejects_paths_that_exceed_the_utf16_limit() -> Result<(), Box<dyn std::error::Error>> {
    let mut path = PathBuf::from(r"\\?\C:\");
    let mut relative = PathBuf::new();
    for _ in 0..164 {
        let component = "x".repeat(200);
        path.push(&component);
        relative.push(component);
    }
    assert!(matches!(
        AbsPath::new(path),
        Err(PathError::TooLong { max: 32_767, .. })
    ));
    assert!(matches!(
        AbsPath::new(r"C:\").and_then(|root| root.join(relative)),
        Err(PathError::TooLong { max: 32_767, .. })
    ));
    Ok(())
}

#[test]
fn with_file_name_replaces_the_final_component() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"C:\a\b")?.with_file_name("c")?;
    assert_eq!(path, AbsPath::new(r"C:\a\c")?);
    assert!(matches!(
        path.with_file_name("bad:name"),
        Err(PathError::InvalidComponent { .. })
    ));
    assert!(matches!(
        path.with_file_name(".."),
        Err(PathError::NotNormalized(_))
    ));
    assert!(matches!(
        path.with_file_name(""),
        Err(PathError::InvalidComponent {
            error: NameError::Empty,
            ..
        })
    ));
    assert!(matches!(
        AbsPath::new(r"C:\")?.with_file_name("c"),
        Err(PathError::Root(_))
    ));
    Ok(())
}

#[test]
fn path_conversion_traits_preserve_the_verbatim_form() -> Result<(), Box<dyn std::error::Error>> {
    let path = AbsPath::new(r"C:\a")?;
    let as_path: &Path = path.as_ref();
    let as_os_str: &std::ffi::OsStr = path.as_ref();
    assert_eq!(as_path, path.as_path());
    assert_eq!(as_os_str, path.as_path().as_os_str());
    assert_eq!(AbsPath::try_from(path.as_path())?, path);
    assert_eq!(AbsPath::try_from(path.clone().into_path_buf())?, path);
    let path_buf: PathBuf = path.clone().into();
    assert_eq!(path_buf, path.as_path());
    Ok(())
}

#[test]
fn long_paths_round_trip_through_filesystem() -> Result<(), Box<dyn std::error::Error>> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let target = std::env::temp_dir()
        .join(format!("fwin-path-{}-{nonce}", std::process::id()))
        .join("a".repeat(220))
        .join("b".repeat(60));
    let path = AbsPath::new(&target)?;
    assert!(path.to_string().len() > 260);
    assert!(!path.to_string().starts_with(r"\\?\"));

    fs::create_dir_all(path.as_path())?;
    fs::write(path.as_path().join("child.txt"), b"ok")?;
    fs::remove_dir_all(path.as_path())?;
    Ok(())
}

#[test]
fn display_omits_verbatim_prefix_for_long_and_reserved_paths()
-> Result<(), Box<dyn std::error::Error>> {
    let long = AbsPath::new(PathBuf::from(r"C:\").join("x".repeat(270)))?;
    let reserved = AbsPath::new(r"\\?\C:\dir\con")?;
    assert!(!long.to_string().starts_with(r"\\?\"));
    assert!(!reserved.to_string().starts_with(r"\\?\"));
    Ok(())
}

#[test]
fn preserves_unpaired_surrogates_and_compares_them_exactly()
-> Result<(), Box<dyn std::error::Error>> {
    let name = std::ffi::OsString::from_wide(&[u16::from(b'x'), 0xd800]);
    let other_name = std::ffi::OsString::from_wide(&[u16::from(b'x'), 0xd801]);
    let first = AbsPath::new(PathBuf::from(r"\\?\C:\").join(name))?;
    let same = AbsPath::new(first.as_path())?;
    let different = AbsPath::new(PathBuf::from(r"\\?\C:\").join(other_name))?;
    assert_eq!(first, same);
    assert!(first.eq_ignore_case(&same));
    assert!(!first.eq_ignore_case(&different));
    Ok(())
}

fn hash(path: &AbsPath) -> u64 {
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    hasher.finish()
}
