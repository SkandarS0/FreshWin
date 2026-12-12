//! The folder structures fwin creates and reads, declared with
//! `#[derive(Layout)]`. Folder names on disk are the field names in
//! `PascalCase`, unless a field has an explicit name.

use fwin_project_layout::{Dir, File, Layout};

/// The `Iso` folder of a project: the ISO images fwin reads and writes.
///
/// ```text
/// Iso\
///   In\
///   Out\
/// ```
#[derive(Layout)]
#[layout(rename_all = "PascalCase")]
pub struct Iso {
    /// `In`: where the source ISO goes.
    pub r#in: Dir,
    /// `Out`: where the customized ISO is written.
    pub out: Dir,
}

/// The `Answer` folder of a project, which holds the unattended-install answer
/// file.
///
/// ```text
/// Answer\
///   autounattend.xml
/// ```
#[derive(Layout)]
#[layout(rename_all = "PascalCase")]
pub struct Answer {
    /// `autounattend.xml`: the answer file Windows Setup reads. Only tracked,
    /// never created by the layout.
    #[layout(name = "autounattend.xml")]
    pub autounattend: File,
}

/// The `Custom` folder of a project: everything that is added to the image.
///
/// ```text
/// Custom\
///   Registry\
///   Drivers\
///   Updates\
///   Answer\
///     autounattend.xml
/// ```
#[derive(Layout)]
#[layout(rename_all = "PascalCase")]
pub struct Custom {
    /// `Registry`: registry changes to apply to the image.
    pub registry: Dir,
    /// `Drivers`: drivers to add to the image.
    pub drivers: Dir,
    /// `Updates`: updates to add to the image.
    pub updates: Dir,
    /// `Answer`: the unattended-install answer file.
    pub answer: Dir<Answer>,
}

/// The folder structure of one fwin project, at
/// `<HOME>\Projects\<PROJECT_NAME>`.
///
/// ```text
/// <PROJECT_NAME>\
///   fwin-project.toml
///   Custom\
///     Registry\
///     Drivers\
///     Updates\
///     Answer\
///       autounattend.xml
///   Iso\
///     In\
///     Out\
///   Logs\
///   Mount\
///   Source\
///   Temp\
/// ```
#[derive(Layout)]
#[layout(rename_all = "PascalCase")]
pub struct ProjectLayout {
    /// `fwin-project.toml`: the project's settings. Only tracked, never
    /// created by the layout; the `new` command writes it.
    #[layout(name = "fwin-project.toml")]
    pub config: File,
    /// `Custom`: everything that is added to the image.
    pub custom: Dir<Custom>,
    /// `Iso`: the input and output ISO images.
    pub iso: Dir<Iso>,
    /// `Logs`: logs of the project's runs.
    pub logs: Dir,
    /// `Mount`: where the image is mounted while it is modified.
    pub mount: Dir,
    /// `Source`: the extracted source image.
    pub source: Dir,
    /// `Temp`: scratch space for the project.
    pub temp: Dir,
}

/// The folder structure of fwin's home directory (`--home`).
///
/// ```text
/// <HOME>\
///   fwin.toml
///   Projects\
/// ```
#[derive(Layout)]
#[layout(rename_all = "PascalCase")]
pub struct AppLayout {
    /// `fwin.toml`: fwin's own settings. Only tracked; a default file is
    /// written on the first run.
    #[layout(name = "fwin.toml")]
    pub config: File,
    /// `Projects`: one subfolder per project.
    pub projects: Dir,
}
