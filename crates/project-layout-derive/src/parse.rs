use proc_macro2::Span;
use syn::{
    Attribute, Data, DeriveInput, Error, Expr, Field, Fields, Ident, LitBool, LitStr, Result,
    Token, Type, ext::IdentExt, spanned::Spanned,
};

use crate::case::RenameRule;

pub struct LayoutInput {
    pub ident: Ident,
    pub fields: Vec<LayoutField>,
}

pub struct LayoutField {
    pub ident: Ident,
    pub kind: FieldKind,
    pub name: String,
    pub redundant_skip: Option<Span>,
}

pub enum FieldKind {
    File(SeedKind),
    Dir,
}

pub enum SeedKind {
    Skip,
    Empty,
    Content(Expr),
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

        let rename = parse_rename_all(&input.attrs)?;

        let fields = named
            .named
            .iter()
            .map(|field| LayoutField::parse(field, rename))
            .collect::<Result<Vec<_>>>()?;

        Ok(Self {
            ident: input.ident.clone(),
            fields,
        })
    }
}

fn parse_rename_all(attrs: &[Attribute]) -> Result<Option<RenameRule>> {
    let mut rule = None;

    for attr in attrs.iter().filter(|attr| attr.path().is_ident("layout")) {
        attr.parse_nested_meta(|meta| {
            if !meta.path.is_ident("rename_all") {
                return Err(meta.error("unknown struct attribute, expected `rename_all`"));
            }

            let lit: LitStr = meta.value()?.parse()?;
            let parsed = RenameRule::parse(&lit.value()).ok_or_else(|| {
                Error::new(
                    lit.span(),
                    format!(
                        "unknown case `{}`, expected one of: {}",
                        lit.value(),
                        RenameRule::EXPECTED
                    ),
                )
            })?;

            rule = Some(parsed);
            Ok(())
        })?;
    }

    Ok(rule)
}

#[derive(Default)]
struct FieldAttrs {
    name: Option<LitStr>,
    content: Option<Expr>,
    content_file: Option<LitStr>,
    skip: Option<(bool, Span)>,
}

fn parse_field_attrs(attrs: &[Attribute]) -> Result<FieldAttrs> {
    let mut out = FieldAttrs::default();

    for attr in attrs.iter().filter(|attr| attr.path().is_ident("layout")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                out.name = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("content") {
                out.content = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("content_file") {
                out.content_file = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("skip") {
                // `skip = false`, or a bare `skip` which means `skip = true`.
                let value = if meta.input.peek(Token![=]) {
                    meta.value()?.parse::<LitBool>()?.value
                } else {
                    true
                };
                out.skip = Some((value, meta.path.span()));
            } else {
                return Err(meta.error(
                    "unknown field attribute, expected `name`, `content`, `content_file` or `skip`",
                ));
            }
            Ok(())
        })?;
    }

    Ok(out)
}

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
        "layout fields must be `File` or `Dir<T>`",
    ))
}

impl LayoutField {
    fn parse(field: &Field, rename: Option<RenameRule>) -> Result<Self> {
        let Some(ident) = field.ident.clone() else {
            return Err(Error::new_spanned(field, "`Layout` needs named fields"));
        };
        let attrs = parse_field_attrs(&field.attrs)?;

        // `r#in` must become "in", so strip the raw-identifier prefix.
        let name = match &attrs.name {
            Some(lit) => lit.value(),
            None => {
                let base = ident.unraw().to_string();
                match rename {
                    Some(rule) => rule.apply(&base),
                    None => base,
                }
            }
        };

        if !is_file_type(&field.ty)? {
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
            if let Some((_, span)) = attrs.skip {
                return Err(Error::new(span, "`skip` is only valid on `File` fields"));
            }
            return Ok(Self {
                ident,
                kind: FieldKind::Dir,
                name,
                redundant_skip: None,
            });
        }

        let content = match (attrs.content, attrs.content_file) {
            (Some(_), Some(lit)) => {
                return Err(Error::new_spanned(
                    lit,
                    "`content` and `content_file` cannot be used together",
                ));
            }
            (Some(expr), None) => Some(expr),
            (None, Some(lit)) => Some(content_file_expr(&lit)),
            (None, None) => None,
        };

        let (seed, redundant_skip) = match (content, attrs.skip) {
            (Some(_), Some((true, span))) => {
                return Err(Error::new(
                    span,
                    "`skip = true` contradicts `content`: a file with content is always created",
                ));
            }
            (Some(expr), skip) => (
                SeedKind::Content(expr),
                skip.and_then(|(value, span)| (!value).then_some(span)),
            ),
            (None, Some((false, _))) => (SeedKind::Empty, None),
            (None, _) => (SeedKind::Skip, None),
        };

        Ok(Self {
            ident,
            kind: FieldKind::File(seed),
            name,
            redundant_skip,
        })
    }
}

fn content_file_expr(path: &LitStr) -> Expr {
    syn::parse_quote_spanned! { path.span() =>
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", #path))
    }
}
