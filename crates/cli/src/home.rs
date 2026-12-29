//! Works out fwin's home directory and records how it was chosen.

use crate::layout::AppLayout;
use fwin_fs::{EntryKind, FsError, entry_kind};
use fwin_path::{AbsPath, PathError};
use fwin_project_layout::Dir;
use std::env;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

/// The environment variable that can set the home directory.
const ENV_VAR: &str = "FWIN_HOME";

/// How the home directory was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeSource {
    /// The `--home` flag.
    Flag,
    /// The `FWIN_HOME` environment variable.
    Env,
    /// The nearest directory, from the current one upwards, with a `fwin.toml`.
    Discovered,
    /// The `%USERPROFILE%\fwin` fallback.
    UserProfile,
}

impl fmt::Display for HomeSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Flag => "from --home",
            Self::Env => "from FWIN_HOME",
            Self::Discovered => "found fwin.toml in the current or a parent directory",
            Self::UserProfile => "default location in your user profile",
        })
    }
}

/// fwin's home directory and how it was chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home {
    path: AbsPath,
    source: HomeSource,
}

#[derive(Debug, thiserror::Error)]
pub enum HomeError {
    #[error("cannot read the current directory: {0}")]
    CurrentDir(#[source] io::Error),
    #[error("invalid home path '{}' ({origin}): {error}", path.display())]
    InvalidPath {
        origin: HomeSource,
        path: PathBuf,
        #[source]
        error: PathError,
    },
    #[error("cannot inspect fwin home config: {0}")]
    Filesystem(#[from] FsError),
    #[error(
        "cannot determine fwin's home: pass --home, set FWIN_HOME, run inside a \
         directory that has a fwin.toml, or set USERPROFILE"
    )]
    NoHomeDir,
}

impl Home {
    /// Resolves the home directory from the real process environment.
    pub fn resolve(flag: Option<&Path>) -> Result<Self, HomeError> {
        Self::resolve_with(
            flag,
            env::var_os(ENV_VAR),
            env::current_dir,
            env::home_dir(),
        )
    }

    /// The resolution order:
    ///
    /// 1. `flag` (`--home`).
    /// 2. `env_home` (`FWIN_HOME`); an empty value counts as not set.
    /// 3. The first directory, walking up from the current one, that
    ///    contains `fwin.toml`.
    /// 4. `<user_profile>\fwin`.
    ///
    /// Paths from 1 and 2 are made absolute. `cwd` is only called when
    /// neither applies. An empty `--home ""` is an error, not "not set".
    fn resolve_with(
        flag: Option<&Path>,
        env_home: Option<OsString>,
        cwd: impl FnOnce() -> io::Result<PathBuf>,
        user_profile: Option<PathBuf>,
    ) -> Result<Self, HomeError> {
        if let Some(path) = flag {
            return Self::explicit(path, HomeSource::Flag);
        }
        if let Some(value) = env_home.filter(|v| !v.is_empty()) {
            return Self::explicit(Path::new(&value), HomeSource::Env);
        }

        let cwd = cwd().map_err(HomeError::CurrentDir)?;
        for dir in cwd.ancestors() {
            if entry_kind(AppLayout::at(dir).config.path())? == Some(EntryKind::File) {
                let path = AbsPath::new(dir).map_err(|error| HomeError::InvalidPath {
                    origin: HomeSource::Discovered,
                    path: dir.to_path_buf(),
                    error,
                })?;
                return Ok(Self {
                    path,
                    source: HomeSource::Discovered,
                });
            }
        }

        let profile = user_profile.ok_or(HomeError::NoHomeDir)?;
        let path = profile.join("fwin");
        let path = AbsPath::new(&path).map_err(|error| HomeError::InvalidPath {
            origin: HomeSource::UserProfile,
            path,
            error,
        })?;
        Ok(Self {
            path,
            source: HomeSource::UserProfile,
        })
    }

    fn explicit(path: &Path, source: HomeSource) -> Result<Self, HomeError> {
        let absolute = AbsPath::new(path).map_err(|error| HomeError::InvalidPath {
            origin: source,
            path: path.to_path_buf(),
            error,
        })?;
        Ok(Self {
            path: absolute,
            source,
        })
    }

    pub fn path(&self) -> &AbsPath {
        &self.path
    }

    pub fn source(&self) -> HomeSource {
        self.source
    }

    pub(crate) fn layout(&self) -> Dir<AppLayout> {
        AppLayout::at(&self.path)
    }
}

impl fmt::Display for Home {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.path, self.source)
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::fs;

    fn no_cwd() -> io::Result<PathBuf> {
        panic!("the current directory must not be read");
    }

    fn profile() -> Option<PathBuf> {
        Some(PathBuf::from(r"C:\Users\x"))
    }

    #[test]
    fn flag_wins_over_env_and_never_reads_the_cwd() {
        let env_home = Some(OsString::from(r"E:\from-env"));
        let home = Home::resolve_with(Some(Path::new(r"D:\fwin")), env_home, no_cwd, None).unwrap();
        assert_eq!(home.path, AbsPath::new(r"D:\fwin").unwrap());
        assert_eq!(home.source, HomeSource::Flag);
    }

    #[test]
    fn env_is_used_without_a_flag() {
        let env_home = Some(OsString::from(r"E:\from-env"));
        let home = Home::resolve_with(None, env_home, no_cwd, None).unwrap();
        assert_eq!(home.path, AbsPath::new(r"E:\from-env").unwrap());
        assert_eq!(home.source, HomeSource::Env);
    }

    #[test]
    fn empty_env_counts_as_not_set() {
        let root = tempfile::tempdir().unwrap();
        let home = Home::resolve_with(
            None,
            Some(OsString::new()),
            || Ok(root.path().to_path_buf()),
            profile(),
        )
        .unwrap();
        assert_eq!(home.source, HomeSource::UserProfile);
    }

    #[test]
    fn empty_flag_is_an_error() {
        let err = Home::resolve_with(Some(Path::new("")), None, no_cwd, profile());
        assert!(matches!(
            err,
            Err(HomeError::InvalidPath {
                origin: HomeSource::Flag,
                ..
            })
        ));
    }

    #[test]
    fn finds_fwin_toml_in_a_parent() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("a").join("b");
        fs::create_dir_all(&nested).unwrap();
        fs::write(AppLayout::at(root.path()).config.path(), "").unwrap();

        let home = Home::resolve_with(None, None, || Ok(nested), None).unwrap();
        assert_eq!(home.path, AbsPath::new(root.path()).unwrap());
        assert_eq!(home.source, HomeSource::Discovered);
    }

    #[test]
    fn falls_back_to_userprofile() {
        let root = tempfile::tempdir().unwrap();
        let home =
            Home::resolve_with(None, None, || Ok(root.path().to_path_buf()), profile()).unwrap();
        assert_eq!(
            home.path,
            AbsPath::new(PathBuf::from(r"C:\Users\x").join("fwin")).unwrap()
        );
        assert_eq!(home.source, HomeSource::UserProfile);
    }

    #[test]
    fn errors_without_a_home_dir() {
        let root = tempfile::tempdir().unwrap();
        let err = Home::resolve_with(None, None, || Ok(root.path().to_path_buf()), None);
        assert!(matches!(err, Err(HomeError::NoHomeDir)));
    }
}
