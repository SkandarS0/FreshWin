use proc_macro2::{Span, TokenStream};
use quote::{quote, quote_spanned};

use crate::parse::{FieldKind, LayoutField, LayoutInput, SeedKind};

pub fn expand(input: &LayoutInput) -> TokenStream {
    let ident = &input.ident;

    let build_fields = input.fields.iter().map(build_field);
    let create_calls = input.fields.iter().map(create_call);
    let warnings = input
        .fields
        .iter()
        .filter_map(|field| field.redundant_skip)
        .map(redundant_skip_warning);

    quote! {
        impl ::fwin_project_layout::Layout for #ident {
            fn build(path: &::std::path::Path) -> Self {
                Self {
                    #(#build_fields,)*
                }
            }

            fn create_children(&self, force: bool) -> ::fwin_project_layout::Result<()> {
                #(#create_calls)*
                ::std::result::Result::Ok(())
            }
        }

        impl #ident {
            pub fn at(
                root: impl ::std::convert::Into<::std::path::PathBuf>,
            ) -> ::fwin_project_layout::Dir<Self> {
                ::fwin_project_layout::Dir::new(root)
            }
        }

        #(#warnings)*
    }
}

fn build_field(field: &LayoutField) -> TokenStream {
    let ident = &field.ident;
    let name = &field.name;

    let value = match &field.kind {
        FieldKind::Dir => quote! {
            ::fwin_project_layout::Dir::new(path.join(#name))
        },
        FieldKind::File(seed) => {
            let seed = match seed {
                SeedKind::Skip => quote! { ::fwin_project_layout::Seed::Skip },
                SeedKind::Empty => quote! { ::fwin_project_layout::Seed::Empty },
                SeedKind::Content(expr) => {
                    quote! { ::fwin_project_layout::Seed::Content(#expr) }
                }
            };
            quote! {
                ::fwin_project_layout::File::new(path.join(#name), #seed)
            }
        }
    };

    quote! { #ident: #value }
}

fn create_call(field: &LayoutField) -> TokenStream {
    let ident = &field.ident;

    match field.kind {
        FieldKind::Dir => quote! { self.#ident.create_all_with(force)?; },
        FieldKind::File(_) => quote! { self.#ident.create_for_bulk(force)?; },
    }
}

fn redundant_skip_warning(span: Span) -> TokenStream {
    quote_spanned! { span =>
        const _: () = {
            #[deprecated(note = "`skip = false` is redundant when `content` is set")]
            struct RedundantSkip;
            let _ = RedundantSkip;
        };
    }
}
