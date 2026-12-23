//! Validation for a single Windows path component.

#![warn(missing_docs)]

use std::fmt;

/// Windows limits a single component to 255 UTF-16 code units.
const MAX_COMPONENT_UTF16: usize = 255;

/// Characters Windows does not allow in a file or folder name. Control
/// characters are rejected separately.
const FORBIDDEN_CHARS: &str = "<>:\"/\\|?*";

#[cfg(windows)]
pub(crate) fn first_forbidden(mut units: impl Iterator<Item = u16>) -> Option<char> {
    units.find_map(|unit| {
        if unit < 0x20
            || FORBIDDEN_CHARS
                .encode_utf16()
                .any(|forbidden| forbidden == unit)
        {
            char::from_u32(u32::from(unit))
        } else {
            None
        }
    })
}

/// Why a name is not a valid single path component.
///
/// The `Display` text reads as the end of a sentence about the name, for
/// example "invalid name `a|b`: must not contain '|'".
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NameError {
    /// The name is the empty string.
    Empty,
    /// The name is `.` or `..`, which would leave the directory it is joined to.
    DotOrDotDot,
    /// The name is longer than Windows allows for one component.
    TooLong {
        /// The maximum length, in UTF-16 code units.
        max: usize,
    },
    /// A path separator, `:`, another character Windows forbids, or a control
    /// character (including NUL).
    InvalidChar(char),
    /// The name ends with a dot or a space, which Windows silently removes.
    TrailingDotOrSpace,
    /// A reserved device name such as `CON` or `COM1`. Carries the full name.
    Reserved(String),
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("must not be empty"),
            Self::DotOrDotDot => f.write_str("must not be `.` or `..`"),
            Self::TooLong { max } => write!(f, "must be at most {max} UTF-16 code units long"),
            Self::InvalidChar(c) => write!(f, "must not contain {c:?}"),
            Self::TrailingDotOrSpace => {
                f.write_str("must not end with `.` or a space (Windows strips them)")
            }
            Self::Reserved(_) => f.write_str("must not be a reserved Windows device name"),
        }
    }
}

impl std::error::Error for NameError {}

/// Checks that `name` is exactly one path component that Windows can create.
///
/// A valid name is non-empty, is not `.` or `..`, is at most 255 UTF-16 code
/// units long, contains none of `< > : " / \ | ? *` and no control
/// characters, does not end with a dot or a space, and is not a reserved
/// device name such as `CON`, `NUL`, `COM1` or `LPT1` (with or without an
/// extension, so `nul.txt` is reserved too).
///
/// Because it is a single component, `path.join(name)` always stays directly
/// inside `path`. Names that start with a dot, such as `.gitignore`, and names
/// with several dots, such as `a.b.c`, are valid.
///
/// # Errors
///
/// Returns the first rule the name breaks, as a [`NameError`].
///
/// # Examples
///
/// ```
/// use fwin_path::{NameError, validate_component};
///
/// assert_eq!(validate_component("Cargo.toml"), Ok(()));
/// assert_eq!(validate_component("a/b"), Err(NameError::InvalidChar('/')));
/// assert_eq!(
///     validate_component("nul.txt"),
///     Err(NameError::Reserved("nul.txt".into())),
/// );
/// ```
pub fn validate_component(name: &str) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name == "." || name == ".." {
        return Err(NameError::DotOrDotDot);
    }
    if name.encode_utf16().count() > MAX_COMPONENT_UTF16 {
        return Err(NameError::TooLong {
            max: MAX_COMPONENT_UTF16,
        });
    }
    if let Some(c) = name
        .chars()
        .find(|&c| c.is_control() || FORBIDDEN_CHARS.contains(c))
    {
        return Err(NameError::InvalidChar(c));
    }
    if name.ends_with(['.', ' ']) {
        return Err(NameError::TrailingDotOrSpace);
    }
    if is_reserved(name) {
        return Err(NameError::Reserved(name.to_owned()));
    }
    Ok(())
}

/// Windows reserves these device names, with or without an extension
/// (`CON.txt` is reserved too), so only the part before the first dot counts.
fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');

    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    if DEVICES.iter().any(|d| stem.eq_ignore_ascii_case(d)) {
        return true;
    }

    // COM0-COM9 and LPT0-LPT9, including the superscript digits.
    let (Some(prefix), Some(digit)) = (stem.get(..3), stem.get(3..)) else {
        return false;
    };
    (prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT"))
        && matches!(
            digit,
            "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        )
}

#[cfg(test)]
mod tests {
    use super::{NameError, validate_component};

    #[test]
    fn accepts_plain_names() {
        for name in [
            "a",
            "Cargo.toml",
            ".gitignore",
            "my file",
            "a.b.c",
            "console",
            "COM10",
        ] {
            assert_eq!(validate_component(name), Ok(()), "`{name}` should be valid");
        }
    }

    #[test]
    fn rejects_names_that_are_not_one_component() {
        let cases = [
            ("", NameError::Empty),
            (".", NameError::DotOrDotDot),
            ("..", NameError::DotOrDotDot),
            ("/etc/x", NameError::InvalidChar('/')),
            ("a\\b", NameError::InvalidChar('\\')),
            ("a:stream", NameError::InvalidChar(':')),
            ("a\0b", NameError::InvalidChar('\0')),
            ("a.", NameError::TrailingDotOrSpace),
            ("a ", NameError::TrailingDotOrSpace),
            ("CON", NameError::Reserved("CON".into())),
            ("nul.txt", NameError::Reserved("nul.txt".into())),
            ("Com1", NameError::Reserved("Com1".into())),
            ("COM¹", NameError::Reserved("COM¹".into())),
        ];
        for (name, expected) in cases {
            assert_eq!(validate_component(name), Err(expected), "`{name}`");
        }
    }
}
