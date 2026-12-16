//! `#[derive(Store)]`.

use proc_macro_crate::{FoundCrate, crate_name};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::ext::IdentExt;
use syn::{Data, DataEnum, DeriveInput, Fields, GenericParam, Generics, Ident};

/// The path the generated code names the runtime by: the crate itself, its
/// own tests and examples, or a dependent reaching it directly or through
/// `nana-ui`.
pub(crate) fn runtime_path() -> TokenStream {
    match crate_name("nana-ui-runtime") {
        Ok(FoundCrate::Itself) => {
            if std::env::var("CARGO_CRATE_NAME").as_deref() == Ok("nana_ui_runtime") {
                quote!(crate)
            } else {
                quote!(::nana_ui_runtime)
            }
        }
        Ok(FoundCrate::Name(name)) => {
            let name = syn::Ident::new(&name, Span::call_site());
            quote!(::#name)
        }
        Err(_) => match crate_name("nana-ui") {
            Ok(FoundCrate::Name(name)) => {
                let name = syn::Ident::new(&name, Span::call_site());
                quote!(::#name::runtime)
            }
            _ => quote!(::nana_ui::runtime),
        },
    }
}

pub(crate) fn expand(input: &DeriveInput, krate: &TokenStream) -> syn::Result<TokenStream> {
    let name = &input.ident;
    let vis = &input.vis;
    let fields_trait = format_ident!("{name}StoreFields");
    let path = quote!(#krate::view::StorePath);
    let (_, ty_generics, _) = input.generics.split_for_impl();
    let value = quote!(#name #ty_generics);
    let type_params: Vec<&Ident> = input
        .generics
        .type_params()
        .map(|param| &param.ident)
        .collect();
    let accessors = match &input.data {
        Data::Struct(data) => struct_accessors(name, &value, &data.fields, &type_params, krate)?,
        Data::Enum(data) => enum_accessors(name, &value, data, &type_params, krate)?,
        Data::Union(_) => {
            return Err(syn::Error::new_spanned(
                name,
                "`#[derive(Store)]` takes a struct with named fields or an enum",
            ));
        }
    };
    // A store holds `'static` values: every parameter is bound by it, so a
    // field built from them is too.
    let mut where_clause = input
        .generics
        .where_clause
        .clone()
        .unwrap_or_else(|| syn::parse_quote!(where));
    for param in &input.generics.params {
        match param {
            GenericParam::Lifetime(lifetime) => {
                let lifetime = &lifetime.lifetime;
                where_clause
                    .predicates
                    .push(syn::parse_quote!(#lifetime: 'static));
            }
            GenericParam::Type(ty) => {
                let ty = &ty.ident;
                where_clause
                    .predicates
                    .push(syn::parse_quote!(#ty: 'static));
            }
            GenericParam::Const(_) => {}
        }
    }
    let trait_generics = &input.generics.params;
    let trait_args = generic_args(&input.generics);
    let path_param = format_ident!("__NanaStorePath");
    let declarations = accessors.iter().map(|accessor| &accessor.declaration);
    let definitions = accessors.iter().map(|accessor| &accessor.definition);
    let doc = format!("Accessors of `{name}` inside a store (`#[derive(Store)]`).");
    let impl_params = impl_generics_with(&input.generics, &path_param);
    let mut impl_where = where_clause.clone();
    impl_where
        .predicates
        .push(syn::parse_quote!(#path_param: #path<Value = #value>));
    Ok(quote! {
        #[doc = #doc]
        #vis trait #fields_trait<#trait_generics>: #path<Value = #value> + Sized
        #where_clause
        {
            #(#declarations)*
        }

        impl<#impl_params> #fields_trait<#trait_args> for #path_param
        #impl_where
        {
            #(#definitions)*
        }
    })
}

struct Accessor {
    declaration: TokenStream,
    definition: TokenStream,
}

fn struct_accessors(
    name: &Ident,
    value: &TokenStream,
    fields: &Fields,
    type_params: &[&Ident],
    krate: &TokenStream,
) -> syn::Result<Vec<Accessor>> {
    let Fields::Named(fields) = fields else {
        return Err(syn::Error::new_spanned(
            name,
            "`#[derive(Store)]` takes a struct with named fields or an enum",
        ));
    };
    let subfield = quote!(#krate::view::Subfield);
    let set_if_changed = quote!(#krate::view::set_if_changed);
    let reconcile_with = quote!(#krate::view::__reconcile_with);
    let reconcile_probe = quote!(#krate::view::__ReconcileProbe);
    let reconcile_compare = quote!(#krate::view::__ReconcileCompare);
    let mut accessors = Vec::new();
    let mut field_pats = Vec::new();
    let mut generic_field_tys = Vec::new();
    let mut field_reconcile_stmts = Vec::new();
    for (segment, field) in fields.named.iter().enumerate() {
        let ident = field.ident.as_ref().expect("named fields have names");
        let ty = &field.ty;
        let is_generic = type_mentions_any_param(ty, type_params);
        let segment = segment as u32;
        let doc = format!("The `{ident}` field of the `{name}` at this path.");
        accessors.push(Accessor {
            declaration: quote! {
                #[doc = #doc]
                fn #ident(self) -> #subfield<Self, #ty>;
            },
            definition: quote! {
                fn #ident(self) -> #subfield<Self, #ty> {
                    let get: for<'__v> fn(&'__v #value) -> &'__v #ty = |value| &value.#ident;
                    let get_mut: for<'__v> fn(&'__v mut #value) -> &'__v mut #ty =
                        |value| &mut value.#ident;
                    #subfield::__new(self, #segment, get, get_mut)
                }
            },
        });
        let reconcile_method =
            accessor_ident(&format!("reconcile_{}", ident.unraw()), ident.span());
        let reconcile_doc = format!(
            "Reconciles the `{ident}` field of the `{name}` at this path if `next` differs."
        );
        let per_field_where = if is_generic {
            quote!(where #ty: ::core::cmp::PartialEq)
        } else {
            quote!()
        };
        let per_field_body = if is_generic {
            quote!(#set_if_changed(self.#ident(), next))
        } else {
            quote! {
                use #reconcile_compare as _;
                #reconcile_with(self.#ident(), next, |__a, __b| {
                    (&&#reconcile_probe::<#ty>(::core::marker::PhantomData)).__nana_eq(__a, __b)
                })
            }
        };
        accessors.push(Accessor {
            declaration: quote! {
                #[doc = #reconcile_doc]
                #[track_caller]
                fn #reconcile_method(self, next: #ty) -> bool
                #per_field_where;
            },
            definition: quote! {
                #[track_caller]
                fn #reconcile_method(self, next: #ty) -> bool
                #per_field_where
                {
                    #per_field_body
                }
            },
        });
        let binding = format_ident!("__nana_f_{segment}");
        field_pats.push(quote!(#ident: #binding));
        if is_generic {
            generic_field_tys.push(ty);
            field_reconcile_stmts
                .push(quote!(__nana_changed |= #set_if_changed(self.#ident(), #binding);));
        } else {
            field_reconcile_stmts.push(quote! {
                __nana_changed |= #reconcile_with(self.#ident(), #binding, |__a, __b| {
                    (&&#reconcile_probe::<#ty>(::core::marker::PhantomData)).__nana_eq(__a, __b)
                });
            });
        }
    }
    let reconcile_where = if generic_field_tys.is_empty() {
        quote!()
    } else {
        quote!(where #(#generic_field_tys: ::core::cmp::PartialEq),*)
    };
    let reconcile_doc = format!(
        "Reconciles `{name}` field-by-field, writing only the fields whose values changed."
    );
    accessors.push(Accessor {
        declaration: quote! {
            #[doc = #reconcile_doc]
            #[track_caller]
            fn reconcile(self, next: #value) -> bool
            #reconcile_where;
        },
        definition: quote! {
            #[track_caller]
            fn reconcile(self, next: #value) -> bool
            #reconcile_where
            {
                use #reconcile_compare as _;
                let #name { #(#field_pats),* } = next;
                let mut __nana_changed = false;
                #(#field_reconcile_stmts)*
                __nana_changed
            }
        },
    });
    Ok(accessors)
}

/// Per variant, `is_<variant>()`, tracked so that it runs again only when
/// the variant may change, and a guarded path per field:
/// `<variant>_<field>()` for named fields, `<variant>()` for a single
/// unnamed one and `<variant>_<n>()` for several.
fn enum_accessors(
    name: &Ident,
    value: &TokenStream,
    data: &DataEnum,
    type_params: &[&Ident],
    krate: &TokenStream,
) -> syn::Result<Vec<Accessor>> {
    let variant_path = quote!(#krate::view::Variant);
    let variant_is = quote!(#krate::view::__variant_is);
    let set_if_changed = quote!(#krate::view::set_if_changed);
    let same_variant = quote!(#krate::view::__enum_same_variant);
    let reconcile_with = quote!(#krate::view::__reconcile_with);
    let reconcile_probe = quote!(#krate::view::__ReconcileProbe);
    let reconcile_compare = quote!(#krate::view::__ReconcileCompare);
    let mut accessors = Vec::new();
    let mut segment = 0u32;
    let mut generic_enum_field_tys = Vec::new();
    let mut variant_arms = Vec::new();
    for (index, variant) in data.variants.iter().enumerate() {
        let ident = &variant.ident;
        let snake = snake_case(&ident.to_string());
        let index = index as u32;
        let is = accessor_ident(&format!("is_{snake}"), ident.span());
        let pattern = match &variant.fields {
            Fields::Named(_) => quote!(#name::#ident { .. }),
            Fields::Unnamed(_) => quote!(#name::#ident(..)),
            Fields::Unit => quote!(#name::#ident),
        };
        let doc = format!(
            "Whether the `{name}` at this path is `{ident}`. Tracked: runs again only when \
             the value at this path, or above it, is written."
        );
        accessors.push(Accessor {
            declaration: quote! {
                #[doc = #doc]
                #[track_caller]
                fn #is(self) -> bool;
            },
            definition: quote! {
                #[track_caller]
                fn #is(self) -> bool {
                    let test: fn(&#value) -> bool = |value| matches!(value, #pattern);
                    #variant_is(self, #index, test)
                }
            },
        });
        let fields: Vec<_> = variant.fields.iter().collect();
        let mut arm_bindings = Vec::new();
        let mut arm_named_pats = Vec::new();
        let mut arm_stmts = Vec::new();
        for (position, field) in fields.iter().enumerate() {
            let ty = &field.ty;
            let is_generic = type_mentions_any_param(ty, type_params);
            if is_generic {
                generic_enum_field_tys.push(ty);
            }
            let (method, reconcile_name, binding, pattern) = match &field.ident {
                Some(field_ident) => {
                    let method_str = format!("{snake}_{}", field_ident.unraw());
                    (
                        accessor_ident(&method_str, field_ident.span()),
                        format!("reconcile_{method_str}"),
                        field_ident.clone(),
                        quote!(#name::#ident { #field_ident, .. }),
                    )
                }
                None => {
                    let method_str = if fields.len() == 1 {
                        snake.clone()
                    } else {
                        format!("{snake}_{position}")
                    };
                    let method = accessor_ident(&method_str, ident.span());
                    let binding = format_ident!("field");
                    let blanks = (0..fields.len()).map(|other| {
                        if other == position {
                            quote!(#binding)
                        } else {
                            quote!(_)
                        }
                    });
                    let pattern = quote!(#name::#ident(#(#blanks),*));
                    (method, format!("reconcile_{method_str}"), binding, pattern)
                }
            };
            let field_name = match &field.ident {
                Some(field_ident) => format!("`{}`", field_ident.unraw()),
                None => format!("field {position}"),
            };
            let doc = format!(
                "{field_name} of `{name}::{ident}` at this path: leads somewhere only while \
                 the value is that variant."
            );
            let segment_now = segment;
            segment += 1;
            accessors.push(Accessor {
                declaration: quote! {
                    #[doc = #doc]
                    fn #method(self) -> #variant_path<Self, #ty>;
                },
                definition: quote! {
                    fn #method(self) -> #variant_path<Self, #ty> {
                        #[allow(unreachable_patterns)]
                        let get: for<'__v> fn(&'__v #value) -> ::core::option::Option<&'__v #ty> =
                            |value| match value {
                            #pattern => ::core::option::Option::Some(#binding),
                            _ => ::core::option::Option::None,
                        };
                        #[allow(unreachable_patterns)]
                        let get_mut: for<'__v> fn(
                            &'__v mut #value,
                        ) -> ::core::option::Option<&'__v mut #ty> = |value| match value {
                                #pattern => ::core::option::Option::Some(#binding),
                                _ => ::core::option::Option::None,
                            };
                        #variant_path::__new(self, #segment_now, get, get_mut)
                    }
                },
            });
            let reconcile_method = accessor_ident(&reconcile_name, ident.span());
            let reconcile_doc = format!(
                "Reconciles {field_name} of `{name}::{ident}` if currently active and changed."
            );
            let per_field_where = if is_generic {
                quote!(where #ty: ::core::cmp::PartialEq)
            } else {
                quote!()
            };
            let per_field_body = if is_generic {
                quote!(#set_if_changed(self.#method(), next))
            } else {
                quote! {
                    use #reconcile_compare as _;
                    #reconcile_with(self.#method(), next, |__a, __b| {
                        (&&#reconcile_probe::<#ty>(::core::marker::PhantomData)).__nana_eq(__a, __b)
                    })
                }
            };
            accessors.push(Accessor {
                declaration: quote! {
                    #[doc = #reconcile_doc]
                    #[track_caller]
                    fn #reconcile_method(self, next: #ty) -> bool
                    #per_field_where;
                },
                definition: quote! {
                    #[track_caller]
                    fn #reconcile_method(self, next: #ty) -> bool
                    #per_field_where
                    {
                        #per_field_body
                    }
                },
            });
            let arm_binding = format_ident!("__nana_v_{position}");
            if let Some(field_ident) = &field.ident {
                arm_named_pats.push(quote!(#field_ident: #arm_binding));
            }
            if is_generic {
                arm_stmts
                    .push(quote!(__nana_changed |= #set_if_changed(self.#method(), #arm_binding);));
            } else {
                arm_stmts.push(quote! {
                    __nana_changed |= #reconcile_with(self.#method(), #arm_binding, |__a, __b| {
                        (&&#reconcile_probe::<#ty>(::core::marker::PhantomData)).__nana_eq(__a, __b)
                    });
                });
            }
            arm_bindings.push(arm_binding);
        }
        let arm = match &variant.fields {
            Fields::Unit => quote!(#name::#ident => false,),
            Fields::Named(_) => quote! {
                #name::#ident { #(#arm_named_pats),* } => {
                    let mut __nana_changed = false;
                    #(#arm_stmts)*
                    __nana_changed
                }
            },
            Fields::Unnamed(_) => quote! {
                #name::#ident(#(#arm_bindings),*) => {
                    let mut __nana_changed = false;
                    #(#arm_stmts)*
                    __nana_changed
                }
            },
        };
        variant_arms.push(arm);
    }
    let enum_where = if generic_enum_field_tys.is_empty() {
        quote!()
    } else {
        quote!(where #(#generic_enum_field_tys: ::core::cmp::PartialEq),*)
    };
    let reconcile_doc = format!(
        "Reconciles `{name}`: replaces the store when the variant changes, or diffs variant fields in place when the variant matches."
    );
    accessors.push(Accessor {
        declaration: quote! {
            #[doc = #reconcile_doc]
            #[track_caller]
            fn reconcile(self, next: #value) -> bool
            #enum_where;
        },
        definition: quote! {
            #[track_caller]
            fn reconcile(self, next: #value) -> bool
            #enum_where
            {
                use #reconcile_compare as _;
                let ::core::option::Option::Some(__nana_same_variant) =
                    #same_variant(self, &next)
                else {
                    return false;
                };
                if !__nana_same_variant {
                    self.set(next);
                    return true;
                }
                match next {
                    #(#variant_arms)*
                }
            }
        },
    });
    Ok(accessors)
}

fn type_mentions_any_param(ty: &syn::Type, params: &[&Ident]) -> bool {
    if params.is_empty() {
        return false;
    }
    use syn::visit::Visit;
    struct Finder<'a> {
        params: &'a [&'a Ident],
        found: bool,
    }
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_path(&mut self, path: &'ast syn::Path) {
            if path.leading_colon.is_none()
                && let Some(seg) = path.segments.first()
                && self.params.contains(&&seg.ident)
            {
                self.found = true;
                return;
            }
            syn::visit::visit_path(self, path);
        }
    }
    let mut finder = Finder {
        params,
        found: false,
    };
    finder.visit_type(ty);
    finder.found
}

/// `LoadingMore` → `loading_more`.
fn snake_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let chars: Vec<char> = name.chars().collect();
    for (at, &c) in chars.iter().enumerate() {
        if c.is_uppercase() {
            let after_lower =
                at > 0 && (chars[at - 1].is_lowercase() || chars[at - 1].is_numeric());
            let before_lower = chars.get(at + 1).is_some_and(|next| next.is_lowercase());
            let after_upper = at > 0 && chars[at - 1].is_uppercase();
            if after_lower || (after_upper && before_lower) {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// An accessor name, raw when it is a keyword.
fn accessor_ident(name: &str, span: Span) -> Ident {
    match syn::parse_str::<Ident>(name) {
        Ok(_) => Ident::new(name, span),
        Err(_) => Ident::new_raw(name, span),
    }
}

/// The struct's parameters as arguments: `'a, T, N`.
fn generic_args(generics: &Generics) -> TokenStream {
    let args = generics.params.iter().map(|param| match param {
        GenericParam::Lifetime(lifetime) => {
            let lifetime = &lifetime.lifetime;
            quote!(#lifetime)
        }
        GenericParam::Type(ty) => {
            let ident = &ty.ident;
            quote!(#ident)
        }
        GenericParam::Const(constant) => {
            let ident = &constant.ident;
            quote!(#ident)
        }
    });
    quote!(#(#args),*)
}

/// The struct's parameters, without defaults, then the path parameter
/// bound to the struct: what the blanket impl declares.
fn impl_generics_with(generics: &Generics, path_param: &Ident) -> TokenStream {
    let mut params: Vec<TokenStream> = Vec::new();
    for param in &generics.params {
        params.push(match param {
            GenericParam::Lifetime(lifetime) => quote!(#lifetime),
            GenericParam::Type(ty) => {
                let mut ty = ty.clone();
                ty.eq_token = None;
                ty.default = None;
                quote!(#ty)
            }
            GenericParam::Const(constant) => {
                let mut constant = constant.clone();
                constant.eq_token = None;
                constant.default = None;
                quote!(#constant)
            }
        });
    }
    params.push(quote!(#path_param));
    quote!(#(#params),*)
}
