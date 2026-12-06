mod case;
mod generate;
mod parse;

use proc_macro::TokenStream;
use syn::{DeriveInput, parse_macro_input};

/// Derives `Layout` for a struct whose fields are `File`, `Dir` or `Dir<T>`.
///
/// ```ignore
/// #[derive(Layout)]
/// #[layout(rename_all = "kebab-case")]
/// struct Project {
///     #[layout(name = "Cargo.toml", content = "[package]\n")]
///     manifest: File,
///     #[layout(empty)]
///     marker: File,
///     src: Dir<Src>,
/// }
/// ```
///
/// # Struct attributes
///
/// - `rename_all = "..."`: case applied to field names that have no explicit
///   `name`. One of `lowercase`, `UPPERCASE`, `PascalCase`, `camelCase`,
///   `snake_case`, `SCREAMING_SNAKE_CASE`, `kebab-case`.
/// - `crate = "path"`: path to this crate in the generated code, for when it
///   is renamed in `Cargo.toml` or re-exported. Defaults to
///   `::fwin_project_layout`.
///
/// # Field attributes (on `File` fields only, except `name`)
///
/// - `name = "..."`: the file or directory name on disk.
/// - `content = <expr>`: seed the file with this `&'static str`.
/// - `content_file = "path"`: seed the file with the contents of a file,
///   embedded with `include_str!`. The path is relative to the
///   `CARGO_MANIFEST_DIR` of the crate using the derive, **not** to the source
///   file as with a plain `include_str!`.
/// - `empty`: create the file empty.
///
/// A `File` with none of `content`, `content_file` or `empty` is only recorded
/// and is never written by the layout.
///
/// `content`, `content_file` and `empty` are mutually exclusive, and no
/// attribute may be given twice.
///
/// # Generated code
///
/// For a struct `Project`, the derive generates:
///
/// - `impl Layout for Project`, which lets `Project` be used as `Dir<Project>`
///   and as the layout of a nested directory.
/// - `Project::at(root)`, which returns a `Dir<Project>` rooted at `root`.
///   It only computes paths; nothing is created until you call a `create`
///   method on the result.
///
/// The derive accepts only structs with named fields, and only fields of type
/// `File`, `Dir` or `Dir<T>` (see "Field types" below).
///
/// # Names
///
/// A name, explicit or derived, must be a single path component that Windows
/// can create, as checked by `fwin_path_name::validate_component`: not empty,
/// not `.` or `..`, at most 255 UTF-16 code units, none of `< > : " / \ | ? *`
/// or control characters, no trailing `.` or space, and not a reserved device
/// name such as `CON` or `COM1` (with or without an extension).
/// Two fields may not resolve to the same name; names are compared
/// case-insensitively because Windows paths are.
///
/// # Field types
///
/// Fields are recognised by the last segment of the type path (`File`, `Dir`
/// or `Dir<T>`). Type aliases are not followed, and a path like
/// `std::fs::File` passes the derive and then fails to type check.
#[proc_macro_derive(Layout, attributes(layout))]
pub fn derive_layout(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);

    match parse::LayoutInput::from_derive(&input) {
        Ok(layout) => generate::expand(&layout).into(),
        Err(error) => error.to_compile_error().into(),
    }
}
