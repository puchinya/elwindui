//! `#[range]`, `#[step]` and `#[length]` on a field (`docs/specs/dsl_spec.md` §6, Issue #468).
//!
//! A literal is checked here, while compiling. Every other value is checked by the generated code,
//! through `elwindui_core::constraint`: [`setter_guard`] keeps the old value, and
//! [`initial_value`] / [`initial_guard`] panic, as there is none yet.

use std::fmt;

use proc_macro2::TokenStream;
use quote::quote;

use crate::ast::{Attr, FieldDef, FieldKind, Initializer};

/// A number as it is written in an attribute.
#[derive(Debug, Clone, PartialEq)]
pub struct Number {
    text: String,
    integer: Option<i128>,
    float: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Interval {
    start: Number,
    end: Number,
    includes_end: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Constraint {
    Range(Interval),
    Step(Number),
    Length(Interval),
}

impl fmt::Display for Interval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let dots = if self.includes_end { "..=" } else { ".." };
        write!(f, "{}{dots}{}", self.start.text, self.end.text)
    }
}

impl fmt::Display for Constraint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Constraint::Range(range) => write!(f, "#[range({range})]"),
            Constraint::Step(step) => write!(f, "#[step({})]", step.text),
            Constraint::Length(range) => write!(f, "#[length({range})]"),
        }
    }
}

/// The number a literal stands for, with its sign.
fn number(value: &syn::Expr) -> Option<Number> {
    match value {
        syn::Expr::Paren(paren) => number(&paren.expr),
        syn::Expr::Group(group) => number(&group.expr),
        syn::Expr::Unary(syn::ExprUnary {
            op: syn::UnOp::Neg(_),
            expr,
            ..
        }) => {
            let positive = number(expr)?;
            Some(Number {
                text: format!("-{}", positive.text),
                integer: positive.integer.map(|value| -value),
                float: -positive.float,
            })
        }
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Int(value),
            ..
        }) => {
            let integer: i128 = value.base10_parse().ok()?;
            Some(Number {
                text: value.base10_digits().to_string(),
                integer: Some(integer),
                float: integer as f64,
            })
        }
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Float(value),
            ..
        }) => Some(Number {
            text: value.base10_digits().to_string(),
            integer: None,
            float: value.base10_parse().ok()?,
        }),
        _ => None,
    }
}

/// The constraint `attribute` declares, if it is one.
pub fn parse(attribute: &syn::Attribute) -> Option<Result<Constraint, String>> {
    let name = attribute.path().get_ident()?.to_string();
    if !["range", "step", "length"].contains(&name.as_str()) {
        return None;
    }
    let example = match name.as_str() {
        "range" => "`#[range(0..=100)]` or `#[range(0..100)]`",
        "step" => "`#[step(5)]`",
        _ => "`#[length(3..=16)]` or `#[length(3..16)]`",
    };
    let error = || format!("`#[{name}(..)]` is written with numbers: {example}");
    let parsed = attribute
        .parse_args::<syn::Expr>()
        .ok()
        .and_then(|value| match value {
            syn::Expr::Range(range) if name != "step" => {
                let interval = Interval {
                    start: number(range.start.as_deref()?)?,
                    end: number(range.end.as_deref()?)?,
                    includes_end: matches!(range.limits, syn::RangeLimits::Closed(_)),
                };
                Some(match name.as_str() {
                    "range" => Constraint::Range(interval),
                    _ => Constraint::Length(interval),
                })
            }
            value if name == "step" => number(&value).map(Constraint::Step),
            _ => None,
        });
    Some(parsed.ok_or_else(error))
}

/// What a constraint compares: the type of the field without its `Option`.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    Integer,
    F32,
    F64,
    Text,
    Other,
}

fn target(ty: &str) -> (Target, bool) {
    let (inner, optional) = crate::codegen::strip_option(ty);
    let compact: String = inner.chars().filter(|c| !c.is_whitespace()).collect();
    let target = match compact.trim_start_matches("::") {
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32" | "u64" | "u128"
        | "usize" => Target::Integer,
        "f32" => Target::F32,
        "f64" => Target::F64,
        "String" | "std::string::String" | "alloc::string::String" => Target::Text,
        _ => Target::Other,
    };
    (target, optional)
}

impl Target {
    /// The number as a value of this type, widened to compare it.
    fn widen(self, value: &Number) -> f64 {
        match self {
            Target::F32 => f64::from(value.float as f32),
            _ => value.float,
        }
    }

    fn epsilon(self) -> f64 {
        match self {
            Target::F32 => f64::from(f32::EPSILON),
            _ => f64::EPSILON,
        }
    }

    /// The tokens of `value` for a comparison in the generated code.
    fn tokens(self, value: &Number) -> TokenStream {
        let literal: TokenStream = value.text.parse().expect("it was a literal");
        match self {
            Target::F32 => quote! { f64::from(#literal as f32) },
            Target::F64 => quote! { (#literal as f64) },
            _ => quote! { (#literal as i128) },
        }
    }
}

fn of(field: &FieldDef) -> Vec<&Constraint> {
    // `#[step]` counts from the start of a range that the value is known to be in.
    let mut constraints: Vec<&Constraint> = field
        .attrs
        .iter()
        .filter_map(|attribute| match attribute {
            Attr::Constraint(constraint) => Some(constraint),
            _ => None,
        })
        .collect();
    constraints.sort_by_key(|constraint| matches!(constraint, Constraint::Step(_)));
    constraints
}

fn range_start<'a>(constraints: &[&'a Constraint]) -> Option<&'a Number> {
    constraints.iter().find_map(|constraint| match constraint {
        Constraint::Range(range) => Some(&range.start),
        _ => None,
    })
}

/// Whether the constraints of `field` mean something for its kind and its type, and hold for a
/// default written as a literal.
pub fn check_declaration(field: &FieldDef) -> Result<(), String> {
    let name = &field.name;
    let constraints = of(field);
    if constraints.is_empty() {
        return Ok(());
    }
    let bindable = field.attrs.iter().any(|a| matches!(a, Attr::Bindable));
    if bindable
        || !matches!(
            field.kind,
            FieldKind::Param | FieldKind::Prop | FieldKind::Observable
        )
    {
        return Err(format!(
            "field `{name}`: `{}` is for a `#[param]`, a `#[prop]` or an `#[observable]`",
            constraints[0]
        ));
    }
    let (target, optional) = target(&field.ty);
    let mut seen = Vec::new();
    for constraint in &constraints {
        let kind = std::mem::discriminant(*constraint);
        if seen.contains(&kind) {
            return Err(format!(
                "field `{name}`: `{constraint}` is a second constraint of its kind"
            ));
        }
        seen.push(kind);
        let of_numbers = !matches!(constraint, Constraint::Length(_));
        if of_numbers && !matches!(target, Target::Integer | Target::F32 | Target::F64) {
            return Err(format!(
                "field `{name}`: `{constraint}` needs a number type, such as `i32` or `f32`, or an `Option` of one, not `{}`",
                field.ty
            ));
        }
        if !of_numbers && target != Target::Text {
            return Err(format!(
                "field `{name}`: `{constraint}` needs a `String` or an `Option<String>`, not `{}`",
                field.ty
            ));
        }
        let numbers = match constraint {
            Constraint::Range(range) | Constraint::Length(range) => vec![&range.start, &range.end],
            Constraint::Step(step) => vec![step],
        };
        let whole = target == Target::Integer || !of_numbers;
        if whole && numbers.iter().any(|number| number.integer.is_none()) {
            return Err(format!(
                "field `{name}`: `{constraint}` needs whole numbers"
            ));
        }
        let is_empty = match constraint {
            Constraint::Range(range) | Constraint::Length(range) => {
                let (start, end) = (target.widen(&range.start), target.widen(&range.end));
                end < start || (start == end && !range.includes_end)
            }
            Constraint::Step(step) => target.widen(step) <= 0.0,
        };
        if is_empty {
            return Err(format!(
                "field `{name}`: no value can satisfy `{constraint}`"
            ));
        }
    }
    if range_start(&constraints).is_none()
        && let Some(step) = constraints
            .iter()
            .find(|constraint| matches!(constraint, Constraint::Step(_)))
    {
        return Err(format!(
            "field `{name}`: `{step}` needs a `#[range(..)]`, whose start it counts from"
        ));
    }
    // Without one written, a property starts as the default of its type.
    let (default, advice) = match &field.initializer {
        Some(Initializer::Expr(default)) => (default.clone(), ""),
        None if field.kind == FieldKind::Prop && !optional => (
            match target {
                Target::Text => syn::parse_quote! { "" },
                _ => syn::parse_quote! { 0 },
            },
            "; write a `#[prop(default = ..)]` that does, or make it a `#[param]`",
        ),
        _ => return Ok(()),
    };
    if let Some(violation) = literal_violation(field, &default) {
        return Err(format!("field `{name}`: its default {violation}{advice}"));
    }
    Ok(())
}

/// Says that `value` can be a literal that the constraints of `field` exclude.
pub fn literal_violation(field: &FieldDef, value: &syn::Expr) -> Option<String> {
    let constraints = of(field);
    if constraints.is_empty() {
        return None;
    }
    let mut results = Vec::new();
    crate::codegen::literal_checks::result_values(value, &mut results);
    results.iter().find_map(|value| {
        constraints
            .iter()
            .find(|constraint| !literal_satisfies(field, constraint, &constraints, value))
            .map(|constraint| {
                let shown = quote! { #value }.to_string().replace("- ", "-");
                format!("`{shown}` does not satisfy `{constraint}`")
            })
    })
}

/// Whether a literal satisfies `constraint`; anything else may.
fn literal_satisfies(
    field: &FieldDef,
    constraint: &Constraint,
    all: &[&Constraint],
    value: &syn::Expr,
) -> bool {
    let (target, _) = target(&field.ty);
    let within = |value: f64, range: &Interval| {
        let (start, end) = (target.widen(&range.start), target.widen(&range.end));
        start <= value && (value < end || (range.includes_end && value == end))
    };
    match constraint {
        Constraint::Length(range) => match value {
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(text),
                ..
            }) => within(text.value().chars().count() as f64, range),
            _ => true,
        },
        Constraint::Range(range) => {
            let Some(value) = number(value) else {
                return true;
            };
            match (value.integer, range.start.integer, range.end.integer) {
                (Some(value), Some(start), Some(end)) if target == Target::Integer => {
                    start <= value && (value < end || (range.includes_end && value == end))
                }
                _ => within(target.widen(&value), range),
            }
        }
        Constraint::Step(step) => {
            let (Some(value), Some(start)) = (number(value), range_start(all)) else {
                return true;
            };
            if target == Target::Integer {
                let (Some(value), Some(start), Some(step)) =
                    (value.integer, start.integer, step.integer)
                else {
                    return true;
                };
                return value.wrapping_sub(start).wrapping_rem(step) == 0;
            }
            // As `elwindui_core::constraint::on_float_step`.
            let (value, start, step) = (
                target.widen(&value),
                target.widen(start),
                target.widen(step),
            );
            let nearest = start + ((value - start) / step).round() * step;
            let magnitude = value.abs().max(start.abs()).max(step);
            (value - nearest).abs() <= target.epsilon() * 64.0 * magnitude
        }
    }
}

/// An `Option<&'static str>`: the constraint of `field` that the variable `value` violates.
fn violation(field: &FieldDef) -> Option<TokenStream> {
    let constraints = of(field);
    if constraints.is_empty() {
        return None;
    }
    let (target, optional) = target(&field.ty);
    let api = quote! { elwindui::core::constraint };
    let wide = match target {
        Target::F32 | Target::F64 => quote! { (*value as f64) },
        _ => quote! { (*value as i128) },
    };
    let checks = constraints.iter().map(|constraint| {
        let satisfied = match constraint {
            Constraint::Range(range) => {
                let (start, end) = (target.tokens(&range.start), target.tokens(&range.end));
                let includes_end = range.includes_end;
                quote! { #api::in_range(#wide, #start, #end, #includes_end) }
            }
            Constraint::Length(range) => {
                let (start, end) = (target.tokens(&range.start), target.tokens(&range.end));
                let includes_end = range.includes_end;
                quote! {
                    #api::in_range(value.chars().count() as i128, #start, #end, #includes_end)
                }
            }
            Constraint::Step(step) => {
                let start = target.tokens(range_start(&constraints).expect("declared with it"));
                let step = target.tokens(step);
                match target {
                    Target::Integer => quote! { #api::on_integer_step(#wide, #start, #step) },
                    _ => {
                        let epsilon = target.epsilon();
                        quote! { #api::on_float_step(#wide, #start, #step, #epsilon) }
                    }
                }
            }
        };
        let text = constraint.to_string();
        quote! { if !#satisfied { ::core::option::Option::Some(#text) } else }
    });
    let check = quote! { #(#checks)* { ::core::option::Option::None } };
    let found = if optional {
        quote! {
            match &value {
                ::core::option::Option::Some(value) => #check,
                ::core::option::Option::None => ::core::option::Option::None,
            }
        }
    } else {
        quote! {{ let value = &value; #check }}
    };
    Some(quote! {{
        let __elwindui_violated: ::core::option::Option<&'static str> = #found;
        __elwindui_violated
    }})
}

/// The start of a setter of `field`, which takes `value`: a value that is not allowed changes
/// nothing. `notify` still runs, so that an input bound to the field shows the value it kept.
pub fn setter_guard(owner: &str, field: &FieldDef, notify: &TokenStream) -> TokenStream {
    let Some(violation) = violation(field) else {
        return TokenStream::new();
    };
    let name = &field.name;
    quote! {
        if let ::core::option::Option::Some(constraint) = #violation {
            elwindui::core::constraint::warn_ignored(#owner, #name, &value, constraint);
            #notify
            return;
        }
    }
}

/// The start of a function that gives `field` its first `value`.
pub fn initial_guard(owner: &str, field: &FieldDef) -> TokenStream {
    let Some(violation) = violation(field) else {
        return TokenStream::new();
    };
    let name = &field.name;
    quote! {
        if let ::core::option::Option::Some(constraint) = #violation {
            elwindui::core::constraint::reject_initial(#owner, #name, &value, constraint);
        }
    }
}

/// `value`, the first value of `field`, after it was checked.
pub fn initial_value(owner: &str, field: &FieldDef, value: TokenStream) -> TokenStream {
    let guard = initial_guard(owner, field);
    if guard.is_empty() {
        return value;
    }
    let ty: syn::Type = syn::parse_str(&field.ty).expect("field type must parse");
    quote! {{
        let value: #ty = #value;
        #guard
        value
    }}
}
