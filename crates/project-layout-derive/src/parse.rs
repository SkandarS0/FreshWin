use std::collections::HashMap;

use proc_macro2::Span;
use syn::{
    Attribute, Data, DeriveInput, Error, Expr, Field, Fields, Ident, LitStr, Path, Result, Type,
    ext::IdentExt, spanned::Spanned,
};

use crate::case::RenameRule;

pub struct LayoutInput {
    pub ident: Ident,
    /// Path to the `fwin_project_layout` crate, `::fwin_project_layout` unless
    /// overridden with `#[layout(crate = "...")]`.
    pub krate: Path,
    pub fields: Vec<LayoutField>,
}

pub struct LayoutField {
    pub ident: Ident,
    pub kind: FieldKind,
    pub name: String,
    /// Where to point errors about `name`: the literal if given, else the field.
    pub name_span: Span,
}

pub enum FieldKind {
    File(SeedKind),
    Dir,
}

pub enum SeedKind {
    Skip,
    Content(Expr),
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum NameError {
    #[error("must not be empty")]
    Empty,
    #[error("must not be `.` or `..`")]
    DotOrDotDot,
    #[error("must be a single path component, without `/` or `\\`")]
    Separator,
    #[error("must not contain `:` (drive prefixes and NTFS streams)")]
    Colon,
    #[error("must not contain NUL")]
    Nul,
    #[error("must not end with `.` or a space (Windows strips them)")]
    TrailingDotOrSpace,
}

impl LayoutInput {
    pub fn from_derive(input: &DeriveInput) -> Result<Self> {
        if !input.generics.params.is_empty() {
            return Err(Error::new_spanned(
                &input.generics,
                "`Layout` does not support generic structs",
            ));
        }

        let Data::Struct(data) = &input.data else {
            return Err(Error::new_spanned(
                &input.ident,
                "`Layout` can only be derived for structs",
            ));
        };

        let Fields::Named(named) = &data.fields else {
            return Err(Error::new_spanned(
                &input.ident,
                "`Layout` needs a struct with named fields",
            ));
        };

        let attrs = parse_struct_attrs(&input.attrs)?;

        let fields = named
            .named
            .iter()
            .map(|field| LayoutField::parse(field, attrs.rename_all))
            .collect::<Result<Vec<_>>>()?;

        reject_duplicate_names(&fields)?;

        let krate = attrs
            .krate
            .unwrap_or_else(|| syn::parse_quote!(::fwin_project_layout));

        Ok(Self {
            ident: input.ident.clone(),
            krate,
            fields,
        })
    }
}

/// Two fields that resolve to the same name would alias one path on disk.
/// Windows paths are case-insensitive, so names are compared lowercased.
fn reject_duplicate_names(fields: &[LayoutField]) -> Result<()> {
    let mut seen: HashMap<String, &Ident> = HashMap::new();

    for field in fields {
        if let Some(first) = seen.insert(field.name.to_lowercase(), &field.ident) {
            return Err(Error::new(
                field.name_span,
                format!(
                    "`{}` resolves to the name `{}`, which `{}` already uses \
                     (names are compared case-insensitively)",
                    field.ident, field.name, first
                ),
            ));
        }
    }

    Ok(())
}

/// A name must be exactly one path component, so that `path.join(name)` always
/// stays directly inside the parent directory.
fn validate_name(name: &str) -> std::result::Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name == "." || name == ".." {
        return Err(NameError::DotOrDotDot);
    }
    if name.contains(['/', '\\']) {
        return Err(NameError::Separator);
    }
    if name.contains(':') {
        return Err(NameError::Colon);
    }
    if name.contains('\0') {
        return Err(NameError::Nul);
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err(NameError::TrailingDotOrSpace);
    }
    Ok(())
}

#[derive(Default)]
struct StructAttrs {
    rename_all: Option<RenameRule>,
    krate: Option<Path>,
}

fn parse_struct_attrs(attrs: &[Attribute]) -> Result<StructAttrs> {
    let mut out = StructAttrs::default();

    for attr in attrs.iter().filter(|attr| attr.path().is_ident("layout")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("rename_all") {
                if out.rename_all.is_some() {
                    return Err(meta.error("duplicate `rename_all` attribute"));
                }

                let lit: LitStr = meta.value()?.parse()?;
                let rule = RenameRule::parse(&lit.value()).ok_or_else(|| {
                    Error::new(
                        lit.span(),
                        format!(
                            "unknown case `{}`, expected one of: {}",
                            lit.value(),
                            RenameRule::EXPECTED
                        ),
                    )
                })?;
                out.rename_all = Some(rule);
            } else if meta.path.is_ident("crate") {
                if out.krate.is_some() {
                    return Err(meta.error("duplicate `crate` attribute"));
                }

                let lit: LitStr = meta.value()?.parse()?;
                out.krate = Some(lit.parse()?);
            } else {
                return Err(
                    meta.error("unknown struct attribute, expected `rename_all` or `crate`")
                );
            }
            Ok(())
        })?;
    }

    Ok(out)
}

#[derive(Default)]
struct FieldAttrs {
    name: Option<LitStr>,
    content: Option<Expr>,
    content_file: Option<LitStr>,
    empty: Option<Span>,
}

fn parse_field_attrs(attrs: &[Attribute]) -> Result<FieldAttrs> {
    let mut out = FieldAttrs::default();

    for attr in attrs.iter().filter(|attr| attr.path().is_ident("layout")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                if out.name.is_some() {
                    return Err(meta.error("duplicate `name` attribute"));
                }
                out.name = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("content") {
                if out.content.is_some() {
                    return Err(meta.error("duplicate `content` attribute"));
                }
                out.content = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("content_file") {
                if out.content_file.is_some() {
                    return Err(meta.error("duplicate `content_file` attribute"));
                }
                out.content_file = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("empty") {
                if out.empty.is_some() {
                    return Err(meta.error("duplicate `empty` attribute"));
                }
                out.empty = Some(meta.path.span());
            } else {
                return Err(meta.error(
                    "unknown field attribute, expected `name`, `content`, `content_file` or `empty`",
                ));
            }
            Ok(())
        })?;
    }

    Ok(out)
}

/// Fields are recognised by the last segment of their type path: `File`,
/// `Dir` or `Dir<T>`. Aliases are not followed, and a path such as
/// `std::fs::File` is accepted here and then rejected by the type checker.
fn is_file_type(ty: &Type) -> Result<bool> {
    if let Type::Path(type_path) = ty
        && let Some(segment) = type_path.path.segments.last()
    {
        if segment.ident == "File" {
            return Ok(true);
        }
        if segment.ident == "Dir" {
            return Ok(false);
        }
    }

    Err(Error::new_spanned(
        ty,
        "layout fields must be `File`, `Dir` or `Dir<T>`",
    ))
}

fn reject_file_only_attrs(attrs: &FieldAttrs) -> Result<()> {
    if let Some(expr) = &attrs.content {
        return Err(Error::new_spanned(
            expr,
            "`content` is only valid on `File` fields",
        ));
    }
    if let Some(lit) = &attrs.content_file {
        return Err(Error::new_spanned(
            lit,
            "`content_file` is only valid on `File` fields",
        ));
    }
    if let Some(span) = attrs.empty {
        return Err(Error::new(span, "`empty` is only valid on `File` fields"));
    }
    Ok(())
}

impl LayoutField {
    fn parse(field: &Field, rename: Option<RenameRule>) -> Result<Self> {
        let Some(ident) = field.ident.clone() else {
            return Err(Error::new_spanned(field, "`Layout` needs named fields"));
        };
        let attrs = parse_field_attrs(&field.attrs)?;

        // `r#in` must become "in", so strip the raw-identifier prefix.
        let (name, name_span) = match &attrs.name {
            Some(lit) => (lit.value(), lit.span()),
            None => {
                let base = ident.unraw().to_string();
                let name = match rename {
                    Some(rule) => rule.apply(&base),
                    None => base,
                };
                (name, ident.span())
            }
        };

        validate_name(&name)
            .map_err(|why| Error::new(name_span, format!("invalid file name `{name}`: {why}")))?;

        if !is_file_type(&field.ty)? {
            reject_file_only_attrs(&attrs)?;
            return Ok(Self {
                ident,
                kind: FieldKind::Dir,
                name,
                name_span,
            });
        }

        let seed = match (attrs.content, attrs.content_file, attrs.empty) {
            (Some(_), Some(lit), _) => {
                return Err(Error::new_spanned(
                    lit,
                    "`content` and `content_file` cannot be used together",
                ));
            }
            (Some(_), None, Some(span)) | (None, Some(_), Some(span)) => {
                return Err(Error::new(
                    span,
                    "`empty` cannot be combined with `content` or `content_file`",
                ));
            }
            (Some(expr), None, None) => SeedKind::Content(expr),
            (None, Some(lit), None) => SeedKind::Content(content_file_expr(&lit)),
            (None, None, Some(_)) => SeedKind::Content(syn::parse_quote!("")),
            (None, None, None) => SeedKind::Skip,
        };

        Ok(Self {
            ident,
            kind: FieldKind::File(seed),
            name,
            name_span,
        })
    }
}

fn content_file_expr(path: &LitStr) -> Expr {
    syn::parse_quote_spanned! { path.span() =>
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", #path))
    }
}

#[cfg(test)]
mod tests {
    use super::{NameError, validate_name};

    #[test]
    fn accepts_plain_names() {
        for name in ["a", "Cargo.toml", ".gitignore", "my file", "a.b.c"] {
            assert_eq!(validate_name(name), Ok(()), "`{name}` should be valid");
        }
    }

    #[test]
    fn rejects_names_that_are_not_one_component() {
        let cases = [
            ("", NameError::Empty),
            (".", NameError::DotOrDotDot),
            ("..", NameError::DotOrDotDot),
            ("/etc/x", NameError::Separator),
            ("a/b", NameError::Separator),
            ("a\\b", NameError::Separator),
            ("C:x", NameError::Colon),
            ("a:stream", NameError::Colon),
            ("a\0b", NameError::Nul),
            ("a.", NameError::TrailingDotOrSpace),
            ("a ", NameError::TrailingDotOrSpace),
        ];
        for (name, expected) in cases {
            assert_eq!(validate_name(name), Err(expected), "`{name}`");
        }
    }
}
