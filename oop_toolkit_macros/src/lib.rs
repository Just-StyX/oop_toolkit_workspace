use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};
use syn::{
    Attribute, Data, DeriveInput, Expr, Fields, FnArg, Ident, ItemTrait, Lit, LitStr, Meta, Pat, Receiver, ReceiverKind, ReturnType, Token, TraitItem, Type, Visibility, braced, parenthesized, parse::{Parse, ParseStream}, parse_macro_input, punctuated::Punctuated
};

#[derive(Clone, Copy, PartialEq)]
enum FieldAccess {
    Full,     // get, get_mut, set, with
    ReadOnly, // get only
    Skip,     // no getters or setters (still included in `new`)
}

struct FieldValidation {
    predicate: Expr, // e.g., `age >= 18` or `|v| !v.is_empty()` -> we support boolean expr using field name!
    message: LitStr,
}

struct ObjectField<'a> {
    ident: &'a Ident,
    ty: &'a Type,
    access: FieldAccess,
    default_expr: Option<Expr>,
    validations: Vec<FieldValidation>,
}

struct DelegateArgs {
    trait_ident: Ident,
    skipped_methods: Vec<Ident>,
    override_tokens: TokenStream2,
}

#[proc_macro_attribute]
pub fn class(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let mut ast = parse_macro_input!(item as DeriveInput);
    let name = &ast.ident;
    let (impl_generics, ty_generics, where_clause) = ast.generics.split_for_impl();

    match &mut ast.data {
        Data::Struct(data_struct) => {
            let mut parsed_fields = Vec::new();

            if let Fields::Named(fields) = &mut data_struct.fields {
                for field in &mut fields.named {
                    // 1. Force field to be private
                    field.vis = Visibility::Inherited;

                    // 2. Inspect and strip #[skip], #[readonly], and #[default]
                    let (access, default_expr, validations) = match parse_field_attrs(&mut field.attrs) {
                        Ok(v) => v,
                        Err(e) => return e.to_compile_error().into(),
                    };
                    
                    if let Some(ident) = &field.ident {
                        parsed_fields.push(ObjectField {
                            ident,
                            ty: &field.ty,
                            access,
                            default_expr,
                            validations,
                        });
                    }
                }
            }

            let constructor = gen_constructor(&parsed_fields);
            let getters = gen_getters(&parsed_fields);
            let mut_getters = gen_mut_getters(&parsed_fields);
            let setters = gen_setters(&parsed_fields);
            let fluent_setters = gen_fluent_setters(&parsed_fields);

            quote! {
                #ast

                impl #impl_generics #name #ty_generics #where_clause {
                    #constructor
                    #(#getters)*
                    #(#mut_getters)*
                    #(#setters)*
                    #(#fluent_setters)*
                }
            }
            .into()
        }
        Data::Enum(data_enum) => {
            let predicates: Vec<_> = data_enum
                .variants
                .iter()
                .map(|v| {
                    let variant_ident = &v.ident;
                    let fn_name = format_ident!("is_{}", variant_ident.to_string().to_lowercase());
                    let pattern = match v.fields {
                        Fields::Named(_) => quote! { Self::#variant_ident { .. } },
                        Fields::Unnamed(_) => quote! { Self::#variant_ident ( .. ) },
                        Fields::Unit => quote! { Self::#variant_ident },
                    };

                    quote! {
                        pub fn #fn_name(&self) -> bool {
                            matches!(self, #pattern)
                        }
                    }
                })
                .collect(); // <-- Releases the mutable borrow on `ast`

            quote! {
                #ast

                impl #impl_generics #name #ty_generics #where_clause {
                    #(#predicates)*
                }
            }
            .into()
        }
        Data::Union(_) => syn::Error::new_spanned(ast, "#[class] cannot be used on unions")
            .to_compile_error()
            .into(),
    }
}

#[proc_macro_attribute]
pub fn extends(attr: TokenStream, item: TokenStream) -> TokenStream {
    let parent_ty = parse_macro_input!(attr as Type);
    let mut ast = parse_macro_input!(item as DeriveInput);
    let child_name = &ast.ident;
    let (impl_generics, ty_generics, where_clause) = ast.generics.split_for_impl();

    let mut parent_field_ident = None;

    if let Data::Struct(ref mut data_struct) = ast.data {
        if let Fields::Named(ref mut fields) = data_struct.fields {
            for field in &mut fields.named {
                field.attrs.retain(|a| {
                    if a.path().is_ident("super_field") {
                        parent_field_ident = field.ident.clone();
                        false
                    } else {
                        true
                    }
                });
            }
        }
    }

    let Some(base_ident) = parent_field_ident else {
        return syn::Error::new_spanned(
            ast,
            "#[extends(...)] requires one field marked with #[super_field]",
        )
        .to_compile_error()
        .into();
    };

    quote! {
        #ast

        impl #impl_generics ::core::ops::Deref for #child_name #ty_generics #where_clause {
            type Target = #parent_ty;
            fn deref(&self) -> &Self::Target {
                &self.#base_ident
            }
        }

        impl #impl_generics ::core::ops::DerefMut for #child_name #ty_generics #where_clause {
            fn deref_mut(&mut self) -> &mut Self::Target {
                &mut self.#base_ident
            }
        }

        impl #impl_generics ::core::convert::AsRef<#parent_ty> for #child_name #ty_generics #where_clause {
            fn as_ref(&self) -> &#parent_ty {
                &self.#base_ident
            }
        }
    }
    .into()
}

#[proc_macro_attribute]
pub fn virtual_trait(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let trait_ast = parse_macro_input!(item as ItemTrait);
    let trait_ident = &trait_ast.ident;
    let helper_macro = format_ident!("__delegate_{}", trait_ident);

    let method_entries: Vec<_> = trait_ast
        .items
        .iter()
        .filter_map(|item| {
            let TraitItem::Fn(method) = item else {
                return None;
            };
            if method.default.is_some() {
                return None; // Let trait default methods run on `Self` so child overrides work
            }
            let sig = &method.sig;
            let fn_name = &sig.ident;
            let fn_name_str = fn_name.to_string();
            let output = &sig.output;

            let mut receiver_tokens = None;
            let mut arg_names = Vec::new();
            let mut params = Vec::new();

            for input in &sig.inputs {
                match input {
                    FnArg::Receiver(Receiver {
                        kind: ReceiverKind::Reference(_, _, mutability),
                        ..
                    }) => {
                        receiver_tokens = Some(quote! { &#mutability self });
                    }
                    FnArg::Receiver(_) => return None,
                    FnArg::Typed(pat_type) => {
                        if let Pat::Ident(pat_ident) = &*pat_type.pat {
                            let ident = &pat_ident.ident;
                            let ty = &pat_type.ty;
                            arg_names.push(ident.clone());
                            params.push(quote! { #ident: #ty });
                        }
                    }
                }
            }

            let receiver = receiver_tokens?;
            let return_arrow = match output {
                ReturnType::Default => quote! {},
                ReturnType::Type(_, ty) => quote! { -> #ty },
            };

            Some((
                fn_name_str,
                quote! {
                    fn #fn_name(#receiver, #(#params),*) #return_arrow {
                        <Self as ::core::ops::Deref>::Target::#fn_name(self, #(#arg_names),*)
                    }
                },
            ))
        })
        .collect();

    let method_names = method_entries.iter().map(|(name, _)| name);
    let method_impls = method_entries.iter().map(|(_, tokens)| tokens);

    quote! {
            #trait_ast
    
            #[macro_export]
            macro_rules! #helper_macro {
                ($target:ty, { $($overrides:tt)* } $(, $skip:literal)*) => {
                    impl #trait_ident for $target {
                        #(
                            oop_toolkit::__filter_method!(
                                #method_names,
                                [$($skip),*],
                                #method_impls
                            );
                        )*
                        $($overrides)*
                    }
                };
            }
        }
        .into()
}

#[proc_macro_attribute]
pub fn delegate(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = parse_macro_input!(attr as DelegateArgs);
    let ast = parse_macro_input!(item as DeriveInput);
    let struct_name = &ast.ident;
    let trait_ident = &args.trait_ident;
    let helper_macro = format_ident!("__delegate_{}", trait_ident);
    let super_fn = format_ident!("super_{}", trait_ident.to_string().to_lowercase());
    let override_tokens = &args.override_tokens;

    let skip_literals: Vec<String> = args
        .skipped_methods
        .iter()
        .map(|id| id.to_string())
        .collect();

    quote! {
        #ast

        impl #struct_name {
            /// Access the parent (`super`) object as a trait object reference
            pub fn #super_fn(&self) -> &dyn #trait_ident
            where
                Self: ::core::ops::Deref,
                <Self as ::core::ops::Deref>::Target: #trait_ident + Sized,
            {
                &**self
            }
        }

        #helper_macro!(#struct_name, { #override_tokens } #(, #skip_literals)*);
    }
    .into()
}

fn parse_field_attrs(attrs: &mut Vec<Attribute>,) -> syn::Result<(FieldAccess, Option<Expr>, Vec<FieldValidation>)> {
    let mut access = FieldAccess::Full;
    let mut default_expr = None;
    let mut validations = Vec::new();
    let mut error = None;

    attrs.retain(|attr| {
        if attr.path().is_ident("skip") {
            access = FieldAccess::Skip;
            false
        } else if attr.path().is_ident("readonly") {
            access = FieldAccess::ReadOnly;
            false
        } else if attr.path().is_ident("default") {
            match &attr.meta {
                Meta::NameValue(nv) => {
                    if let Expr::Lit(expr_lit) = &nv.value {
                        if let Lit::Str(lit_str) = &expr_lit.lit {
                            default_expr = syn::parse_str::<Expr>(&lit_str.value())
                                .ok()
                                .or_else(|| Some(syn::parse_quote!(#lit_str.into())));
                        } else {
                            default_expr = Some(nv.value.clone());
                        }
                    } else {
                        default_expr = Some(nv.value.clone());
                    }
                }
                Meta::Path(_) => {
                    default_expr = Some(syn::parse_quote!(::core::default::Default::default()));
                }
                _ => {
                    error = Some(syn::Error::new_spanned(
                        attr,
                        "Expected #[default], #[default = 0], or #[default = \"expr\"]",
                    ));
                }
            }
            false
        } else if attr.path().is_ident("validate") {
            let res = attr.parse_args_with(|input: ParseStream| {
                let predicate: Expr = input.parse()?;
                let _: Token![,] = input.parse()?;
                let message: LitStr = input.parse()?;
                Ok(FieldValidation { predicate, message })
            });
            match res {
                Ok(v) => validations.push(v),
                Err(e) => error = Some(e),
            }
            false
        } else {
            true
        }
    });

    if let Some(err) = error {
        Err(err)
    } else {
        Ok((access, default_expr, validations))
    }
}

fn gen_constructor(fields: &[ObjectField]) -> TokenStream2 {
    let has_validations = fields.iter().any(|f| !f.validations.is_empty());

    let params = fields.iter().filter(|f| f.default_expr.is_none()).map(|f| {
        let (ident, ty) = (f.ident, f.ty);
        quote! { #ident: #ty }
    });

    let initializers = fields.iter().map(|f| {
        let ident = f.ident;
        match &f.default_expr {
            Some(expr) => quote! { #ident: #expr },
            None => quote! { #ident },
        }
    });

    if !has_validations {
        return quote! {
            pub fn new(#(#params),*) -> Self {
                Self { #(#initializers),* }
            }
        };
    }

    // Bind defaults to local variables before running validation checks
    let default_bindings = fields.iter().filter_map(|f| {
        let ident = f.ident;
        let expr = f.default_expr.as_ref()?;
        Some(quote! { let #ident = #expr; })
    });

    let checks = fields.iter().flat_map(|f| {
        f.validations.iter().map(|v| {
            let pred = &v.predicate;
            let msg = &v.message;
            quote! {
                if !(#pred) {
                    return ::core::result::Result::Err(::std::string::String::from(#msg));
                }
            }
        })
    });

    let plain_names = fields.iter().map(|f| f.ident);

    quote! {
        pub fn new(#(#params),*) -> ::core::result::Result<Self, ::std::string::String> {
            #(#default_bindings)*
            #(#checks)*
            ::core::result::Result::Ok(Self { #(#plain_names),* })
        }
    }
}

fn gen_getters(fields: &[ObjectField]) -> Vec<TokenStream2> {
    fields
        .iter()
        .filter(|f| f.access != FieldAccess::Skip)
        .map(|f| {
            let (ident, ty) = (f.ident, f.ty);
            let fn_name = format_ident!("get_{}", ident);
            quote! {
                pub fn #fn_name(&self) -> &#ty {
                    &self.#ident
                }
            }
        })
        .collect()
}

fn gen_mut_getters(fields: &[ObjectField]) -> Vec<TokenStream2> {
    fields
        .iter()
        .filter(|f| f.access == FieldAccess::Full)
        .map(|f| {
            let (ident, ty) = (f.ident, f.ty);
            let fn_name = format_ident!("get_{}_mut", ident);
            quote! {
                pub fn #fn_name(&mut self) -> &mut #ty {
                    &mut self.#ident
                }
            }
        })
        .collect()
}

fn gen_setters(fields: &[ObjectField]) -> Vec<TokenStream2> {
    fields
        .iter()
        .filter(|f| f.access == FieldAccess::Full)
        .map(|f| {
            let (ident, ty) = (f.ident, f.ty);
            let fn_name = format_ident!("set_{}", ident);

            if f.validations.is_empty() {
                quote! {
                    pub fn #fn_name(&mut self, value: #ty) {
                        self.#ident = value;
                    }
                }
            } else {
                let checks = f.validations.iter().map(|v| {
                    let pred = &v.predicate;
                    let msg = &v.message;
                    quote! {
                        // Bind field name to `value` so expressions like `age >= 18` work identically
                        let #ident = &value;
                        if !(#pred) {
                            return ::core::result::Result::Err(::std::string::String::from(#msg));
                        }
                    }
                });

                quote! {
                    pub fn #fn_name(&mut self, value: #ty) -> ::core::result::Result<(), ::std::string::String> {
                        #(#checks)*
                        self.#ident = value;
                        ::core::result::Result::Ok(())
                    }
                }
            }
        })
        .collect()
}

fn gen_fluent_setters(fields: &[ObjectField]) -> Vec<TokenStream2> {
    fields
        .iter()
        .filter(|f| f.access == FieldAccess::Full)
        .map(|f| {
            let (ident, ty) = (f.ident, f.ty);
            let fn_name = format_ident!("with_{}", ident);
            quote! {
                pub fn #fn_name(mut self, value: #ty) -> Self {
                    self.#ident = value;
                    self
                }
            }
        })
        .collect()
}

impl Parse for DelegateArgs {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let trait_ident: Ident = input.parse()?;
        let mut skipped_methods = Vec::new();
        let mut override_tokens = TokenStream2::new();

        while input.peek(Token![,]) {
            let _comma: Token![,] = input.parse()?;
            if input.is_empty() {
                break;
            }
            let kw: Ident = input.parse()?;
            if kw == "skip" {
                let content;
                parenthesized!(content in input);
                let idents = Punctuated::<Ident, Token![,]>::parse_terminated(&content)?;
                skipped_methods.extend(idents);
            } else if kw == "override_methods" {
                let content;
                braced!(content in input);
                override_tokens = content.parse()?;
            } else {
                return Err(syn::Error::new_spanned(
                    kw,
                    "Expected `skip(...)` or `override_methods { ... }`",
                ));
            }
        }

        Ok(DelegateArgs {
            trait_ident,
            skipped_methods,
            override_tokens,
        })
    }
}

#[doc(hidden)]
#[proc_macro]
pub fn __filter_method(input: TokenStream) -> TokenStream {
    struct FilterInput {
        name: LitStr,
        skips: Vec<LitStr>,
        body: proc_macro2::TokenStream,
    }
    impl Parse for FilterInput {
        fn parse(input: ParseStream) -> syn::Result<Self> {
            let name: LitStr = input.parse()?;
            let _: Token![,] = input.parse()?;
            let content;
            syn::bracketed!(content in input);
            let skips = Punctuated::<LitStr, Token![,]>::parse_terminated(&content)?
                .into_iter()
                .collect();
            let _: Token![,] = input.parse()?;
            let body: proc_macro2::TokenStream = input.parse()?;
            Ok(FilterInput { name, skips, body })
        }
    }

    let parsed = parse_macro_input!(input as FilterInput);
    if parsed.skips.iter().any(|s| s.value() == parsed.name.value()) {
        TokenStream::new() // Omitted so the user can override it!
    } else {
        parsed.body.into()
    }
}
