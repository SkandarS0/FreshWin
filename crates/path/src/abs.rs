use std::{
    ffi::{OsStr, OsString},
    fmt,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf, Prefix},
};

use crate::{PathError, compare, name::first_forbidden};

const MAX_PATH_UTF16: usize = 32_767;

/// A normalized absolute Windows path stored in `\\?\` form.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AbsPath {
    inner: PathBuf,
}

impl AbsPath {
    /// Resolves and normalizes a path, rejecting unsupported Windows prefixes
    /// and characters that Windows never permits inside a path component.
    ///
    /// # Errors
    ///
    /// Returns [`PathError`] if the path cannot be resolved, is not supported,
    /// contains a forbidden character, or exceeds the Windows path limit.
    pub fn new(path: impl AsRef<Path>) -> Result<Self, PathError> {
        let input = path.as_ref();
        if input.as_os_str().is_empty() {
            return Err(PathError::Empty);
        }

        let input_path = input.to_path_buf();
        let source = match first_prefix(input) {
            Some(Prefix::DeviceNS(_)) => {
                return Err(PathError::DeviceNamespace(input_path));
            }
            Some(Prefix::VerbatimUNC(server, share)) if server.is_empty() || share.is_empty() => {
                return Err(PathError::UnsupportedPrefix(input_path));
            }
            Some(Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _)) => {
                if has_dot_component(input) {
                    return Err(PathError::NotNormalized(input_path));
                }
                input.to_path_buf()
            }
            Some(Prefix::Verbatim(_)) => {
                return Err(PathError::UnsupportedPrefix(input_path));
            }
            Some(Prefix::Disk(_) | Prefix::UNC(_, _)) | None => {
                let absolute = std::path::absolute(input).map_err(|source| PathError::Resolve {
                    path: input_path.clone(),
                    source,
                })?;
                match first_prefix(&absolute) {
                    Some(Prefix::DeviceNS(_)) => {
                        return Err(PathError::DeviceNamespace(input_path));
                    }
                    Some(Prefix::Disk(_) | Prefix::UNC(_, _)) => {}
                    _ => return Err(PathError::UnsupportedPrefix(input_path)),
                }
                absolute
            }
        };

        if !source
            .components()
            .any(|component| matches!(component, Component::RootDir))
            && matches!(
                first_prefix(&source),
                Some(Prefix::Disk(_) | Prefix::VerbatimDisk(_))
            )
        {
            return Err(PathError::UnsupportedPrefix(input_path));
        }

        let mut components = Vec::new();
        for component in source.components() {
            match component {
                Component::Prefix(_) | Component::RootDir | Component::CurDir => {}
                Component::Normal(name) => {
                    if let Some(c) = first_forbidden(name.encode_wide()) {
                        return Err(PathError::InvalidComponent {
                            path: input_path,
                            error: crate::NameError::InvalidChar(c),
                        });
                    }
                    components.push(name.to_os_string());
                }
                Component::ParentDir => {
                    if is_verbatim(&source) {
                        return Err(PathError::NotNormalized(input_path));
                    }
                    components.pop();
                }
            }
        }

        let prefix = first_prefix(&source)
            .ok_or_else(|| PathError::UnsupportedPrefix(input.to_path_buf()))?;
        let inner = compose(prefix, &components, &input_path)?;
        Ok(Self { inner })
    }

    /// Returns the stored verbatim path.
    pub fn as_path(&self) -> &Path {
        &self.inner
    }

    /// Returns a non-verbatim spelling when `dunce` considers it equivalent.
    pub fn simplified(&self) -> &Path {
        dunce::simplified(&self.inner)
    }

    /// Consumes the value and returns its stored verbatim path.
    pub fn into_path_buf(self) -> PathBuf {
        self.inner
    }

    /// Returns the final path component, or `None` for a root.
    pub fn file_name(&self) -> Option<&OsStr> {
        self.inner.file_name()
    }

    /// Returns the parent path, or `None` when this path is a root.
    pub fn parent(&self) -> Option<AbsPath> {
        if self.is_root() {
            return None;
        }
        self.inner.parent().map(|inner| AbsPath {
            inner: inner.to_path_buf(),
        })
    }

    /// Yields this path and each parent in order, ending at its root.
    pub fn ancestors(&self) -> impl Iterator<Item = AbsPath> + '_ {
        std::iter::successors(Some(self.clone()), |path| path.parent())
    }

    /// Returns whether this path is a drive or share root.
    pub fn is_root(&self) -> bool {
        self.inner.file_name().is_none()
    }

    /// Joins a relative path, normalizing `.` and `..` without leaving the root.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::NotRelative`] for a rooted or prefixed path,
    /// [`PathError::InvalidComponent`] for a forbidden character, or
    /// [`PathError::TooLong`] when the result exceeds the Windows path limit.
    pub fn join(&self, relative: impl AsRef<Path>) -> Result<AbsPath, PathError> {
        let relative = relative.as_ref();
        if relative
            .components()
            .any(|component| matches!(component, Component::Prefix(_) | Component::RootDir))
        {
            return Err(PathError::NotRelative(relative.to_path_buf()));
        }

        let mut components = normal_components(&self.inner);
        for component in relative.components() {
            match component {
                Component::Normal(name) => {
                    if let Some(c) = first_forbidden(name.encode_wide()) {
                        return Err(PathError::InvalidComponent {
                            path: relative.to_path_buf(),
                            error: crate::NameError::InvalidChar(c),
                        });
                    }
                    components.push(name.to_os_string());
                }
                Component::ParentDir => {
                    components.pop();
                }
                Component::CurDir => {}
                Component::Prefix(_) | Component::RootDir => {
                    return Err(PathError::NotRelative(relative.to_path_buf()));
                }
            }
        }

        let prefix = first_prefix(&self.inner)
            .ok_or_else(|| PathError::UnsupportedPrefix(self.inner.clone()))?;
        let inner = compose(prefix, &components, relative)?;
        Ok(AbsPath { inner })
    }

    /// Returns this path with its final component replaced by `name`.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::Root`] for a root and
    /// [`PathError::InvalidComponent`] when `name` contains a forbidden
    /// character.
    pub fn with_file_name(&self, name: impl AsRef<OsStr>) -> Result<AbsPath, PathError> {
        if self.is_root() {
            return Err(PathError::Root(self.inner.clone()));
        }

        let name = name.as_ref();
        let name_path = PathBuf::from(name);
        if let Some(c) = first_forbidden(name.encode_wide()) {
            return Err(PathError::InvalidComponent {
                path: name_path,
                error: crate::NameError::InvalidChar(c),
            });
        }
        if name == OsStr::new(".") || name == OsStr::new("..") {
            return Err(PathError::NotNormalized(name_path));
        }
        if name.is_empty() {
            return Err(PathError::InvalidComponent {
                path: name_path,
                error: crate::NameError::Empty,
            });
        }

        let mut components = normal_components(&self.inner);
        components.pop();
        components.push(name.to_os_string());
        let prefix = first_prefix(&self.inner)
            .ok_or_else(|| PathError::UnsupportedPrefix(self.inner.clone()))?;
        let inner = compose(prefix, &components, &name_path)?;
        Ok(AbsPath { inner })
    }

    /// Compares paths component by component using an approximation of the
    /// NTFS case table. Authoritative checks must canonicalize both sides first;
    /// the OS returns on-disk case for existing path components.
    pub fn eq_ignore_case(&self, other: &AbsPath) -> bool {
        compare_paths(&self.inner, &other.inner, false)
    }

    /// Returns whether this path starts with `base` using case-insensitive,
    /// component-aware comparison.
    pub fn starts_with_ignore_case(&self, base: &AbsPath) -> bool {
        compare_paths(&self.inner, &base.inner, true)
    }
}

impl AsRef<Path> for AbsPath {
    fn as_ref(&self) -> &Path {
        self.as_path()
    }
}

impl AsRef<OsStr> for AbsPath {
    fn as_ref(&self) -> &OsStr {
        self.inner.as_os_str()
    }
}

impl From<AbsPath> for PathBuf {
    fn from(path: AbsPath) -> Self {
        path.inner
    }
}

impl TryFrom<&Path> for AbsPath {
    type Error = PathError;

    fn try_from(path: &Path) -> Result<Self, Self::Error> {
        Self::new(path)
    }
}

impl TryFrom<PathBuf> for AbsPath {
    type Error = PathError;

    fn try_from(path: PathBuf) -> Result<Self, Self::Error> {
        Self::new(path)
    }
}

impl fmt::Display for AbsPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let units: Vec<u16> = self.inner.as_os_str().encode_wide().collect();
        let display = if starts_with_units(&units, "\\\\?\\UNC\\") {
            let mut display = String::from("\\\\");
            display.push_str(&String::from_utf16_lossy(&units[8..]));
            display
        } else {
            String::from_utf16_lossy(&units[4..])
        };
        f.write_str(&display)
    }
}

fn first_prefix(path: &Path) -> Option<Prefix<'_>> {
    match path.components().next()? {
        Component::Prefix(prefix) => Some(prefix.kind()),
        _ => None,
    }
}

fn is_verbatim(path: &Path) -> bool {
    matches!(
        first_prefix(path),
        Some(Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _) | Prefix::Verbatim(_))
    )
}

fn has_dot_component(path: &Path) -> bool {
    let Some(prefix) = first_prefix(path) else {
        return false;
    };
    let mut start = match prefix {
        Prefix::VerbatimDisk(_) => 6,
        Prefix::VerbatimUNC(server, share) => {
            8 + server.encode_wide().count() + 1 + share.encode_wide().count()
        }
        _ => return false,
    };
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if units.get(start) == Some(&u16::from(b'\\')) {
        start += 1;
    }
    units[start..]
        .split(|unit| *unit == u16::from(b'\\'))
        .any(|part| part == [u16::from(b'.')] || part == [u16::from(b'.'), u16::from(b'.')])
}

fn normal_components(path: &Path) -> Vec<OsString> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_os_string()),
            _ => None,
        })
        .collect()
}

fn compose(
    prefix: Prefix<'_>,
    components: &[OsString],
    input: &Path,
) -> Result<PathBuf, PathError> {
    let mut units: Vec<u16> = match prefix {
        Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
            let mut units: Vec<_> = "\\\\?\\".encode_utf16().collect();
            units.push(u16::from(drive.to_ascii_uppercase()));
            units.extend(":\\".encode_utf16());
            units
        }
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            if server.is_empty() || share.is_empty() {
                return Err(PathError::UnsupportedPrefix(input.to_path_buf()));
            }
            let mut units: Vec<_> = "\\\\?\\UNC\\".encode_utf16().collect();
            units.extend(server.encode_wide());
            units.push(u16::from(b'\\'));
            units.extend(share.encode_wide());
            units.push(u16::from(b'\\'));
            units
        }
        Prefix::DeviceNS(_) | Prefix::Verbatim(_) => {
            return Err(PathError::UnsupportedPrefix(input.to_path_buf()));
        }
    };

    for component in components {
        if !units.ends_with(&[u16::from(b'\\')]) {
            units.push(u16::from(b'\\'));
        }
        units.extend(component.encode_wide());
    }

    if units.len() > MAX_PATH_UTF16 {
        return Err(PathError::TooLong {
            path: input.to_path_buf(),
            max: MAX_PATH_UTF16,
        });
    }

    Ok(PathBuf::from(OsString::from_wide(&units)))
}

fn compare_paths(a: &Path, b: &Path, prefix_only: bool) -> bool {
    let mut a_components = a.components();
    let mut b_components = b.components();
    loop {
        match (a_components.next(), b_components.next()) {
            (Some(a), Some(b)) if compare::eq_ignore_case(a.as_os_str(), b.as_os_str()) => {}
            (Some(_), None) => return prefix_only,
            (Some(_), Some(_)) | (None, Some(_)) => return false,
            (None, None) => return true,
        }
    }
}

fn starts_with_units(units: &[u16], prefix: &str) -> bool {
    let prefix: Vec<u16> = prefix.encode_utf16().collect();
    units.starts_with(&prefix)
}
