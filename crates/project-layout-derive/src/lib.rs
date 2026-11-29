mod case;
mod generate;
mod parse;

use proc_macro::TokenStream;
use syn::{DeriveInput, parse_macro_input};

#[proc_macro_derive(Layout, attributes(layout))]
pub fn derive_layout(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);

    match parse::LayoutInput::from_derive(&input) {
        Ok(layout) => generate::expand(&layout).into(),
        Err(error) => error.to_compile_error().into(),
    }
}
