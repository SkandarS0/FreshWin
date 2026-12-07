use proc_macro2::TokenStream;
use quote::quote;
use syn::Path;

use crate::parse::{FieldKind, LayoutField, LayoutInput, SeedKind};

pub fn expand(input: &LayoutInput) -> TokenStream {
    let ident = &input.ident;
    let krate = &input.krate;

    let build_fields = input.fields.iter().map(|field| build_field(field, krate));
    let create_calls = input.fields.iter().map(|field| create_call(field, krate));

    quote! {
        impl #krate::Layout for #ident {
            fn build(path: &::std::path::Path) -> Self {
                Self {
                    #(#build_fields,)*
                }
            }

            fn create_children(
                &self,
                overwrite: #krate::__private::Overwrite,
            ) -> ::std::result::Result<(), #krate::LayoutError> {
                #(#create_calls)*
                ::std::result::Result::Ok(())
            }
        }

        impl #ident {
            /// Builds this layout rooted at `root`. Touches nothing on disk;
            /// call `create_all` on the result to create it.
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

fn create_call(field: &LayoutField, krate: &Path) -> TokenStream {
    let ident = &field.ident;

    match field.kind {
        FieldKind::Dir => quote! { #krate::__private::create_dir(&self.#ident, overwrite)?; },
        FieldKind::File(_) => quote! { #krate::__private::create_file(&self.#ident, overwrite)?; },
    }
}
