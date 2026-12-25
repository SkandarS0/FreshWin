use proc_macro2::TokenStream;
use quote::quote;
use syn::Path;

use crate::parse::{FieldKind, LayoutField, LayoutInput, SeedKind};

pub fn expand(input: &LayoutInput) -> TokenStream {
    let ident = &input.ident;
    let krate = &input.krate;

    let build_fields = input.fields.iter().map(|field| build_field(field, krate));
    let append_calls = input.fields.iter().map(|field| append_call(field, krate));

    quote! {
        impl #krate::Layout for #ident {
            fn build(path: &::std::path::Path) -> Self {
                Self {
                    #(#build_fields,)*
                }
            }

            fn append_entries(
                &self,
                entries: &mut ::std::vec::Vec<#krate::Entry>,
            ) {
                #(#append_calls)*
            }
        }

        impl #ident {
            /// Builds this layout rooted at `root`. Touches nothing on disk;
            /// call `entries` on the result to describe it.
            pub fn at(
                root: impl ::std::convert::Into<::std::path::PathBuf>,
            ) -> #krate::Dir<Self> {
                #krate::Dir::new(root)
            }
        }
    }
}

fn build_field(field: &LayoutField, krate: &Path) -> TokenStream {
    let ident = &field.ident;
    let name = &field.name;

    let value = match &field.kind {
        FieldKind::Dir => quote! {
            #krate::Dir::new(path.join(#name))
        },
        FieldKind::File(seed) => {
            let seed = match seed {
                SeedKind::Skip => quote! { #krate::__private::Seed::Skip },
                SeedKind::Content(expr) => quote! { #krate::__private::Seed::Content(#expr) },
            };
            quote! {
                #krate::__private::new_file(path.join(#name), #seed)
            }
        }
    };

    quote! { #ident: #value }
}

fn append_call(field: &LayoutField, krate: &Path) -> TokenStream {
    let ident = &field.ident;

    match field.kind {
        FieldKind::Dir => quote! { #krate::__private::append_dir(&self.#ident, entries); },
        FieldKind::File(_) => quote! { #krate::__private::append_file(&self.#ident, entries); },
    }
}
