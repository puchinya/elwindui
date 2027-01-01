//! The standard macros whose arguments the DSL reads (`docs/specs/dsl_spec.md` §9, Issue #468).
//!
//! `syn` leaves the arguments of a macro as raw tokens. For the macros listed here their grammar is
//! known, so every dependency scan and every rewriting reads them like any other expression.

use syn::parse::Parser as _;

/// Each macro with the position of its format string, if it has one.
const MACROS: [(&str, Option<usize>); 18] = [
    ("format", Some(0)),
    ("format_args", Some(0)),
    ("vec", None),
    ("print", Some(0)),
    ("println", Some(0)),
    ("eprint", Some(0)),
    ("eprintln", Some(0)),
    ("write", Some(1)),
    ("writeln", Some(1)),
    ("panic", Some(0)),
    ("assert", Some(1)),
    ("assert_eq", Some(2)),
    ("assert_ne", Some(2)),
    ("debug_assert", Some(1)),
    ("debug_assert_eq", Some(2)),
    ("debug_assert_ne", Some(2)),
    ("dbg", None),
    // Read through `as_match`; listed so that it counts as a macro with known arguments.
    ("matches", None),
];

fn known(call: &syn::Macro) -> Option<(&'static str, Option<usize>)> {
    let name = &call.path.segments.last()?.ident;
    MACROS.into_iter().find(|(known, _)| name == known)
}

/// The arguments of `call`, in order, if it is one of these macros and takes a list of expressions.
/// A named argument (`name = value`) is an assignment expression.
pub(crate) fn arguments(call: &syn::Macro) -> Option<Vec<syn::Expr>> {
    let (name, _) = known(call)?;
    if name == "matches" {
        return None;
    }
    syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated
        .parse2(call.tokens.clone())
        .ok()
        .map(|arguments| arguments.into_iter().collect())
}

/// Whether `call` is made for what it does, not for a value built from its arguments.
pub(crate) fn only_borrows(call: &syn::Macro) -> bool {
    known(call).is_some_and(|(name, _)| !matches!(name, "format" | "format_args" | "vec"))
}

/// The names that the format string of `call` captures from the code around it (`"{name}"`),
/// without those an explicit named argument gives.
pub(crate) fn captured_names(call: &syn::Macro, arguments: &[syn::Expr]) -> Vec<String> {
    let format = known(call)
        .and_then(|(_, format)| arguments.get(format?))
        .and_then(string_literal);
    let Some(format) = format else {
        return Vec::new();
    };
    let named: Vec<String> = arguments
        .iter()
        .filter_map(|argument| match argument {
            syn::Expr::Assign(named) => match named.left.as_ref() {
                syn::Expr::Path(name) => name.path.get_ident().map(ToString::to_string),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let mut names = inline_names(&format.value());
    names.retain(|name| !named.contains(name));
    names
}

/// `matches!(value, pattern if guard)` as the `match` it stands for, so that whoever walks the
/// expression treats the names the pattern binds like those of any other arm.
pub(crate) fn as_match(call: &syn::Macro) -> Option<syn::Expr> {
    if known(call)?.0 != "matches" {
        return None;
    }
    let parse = |input: syn::parse::ParseStream| -> syn::Result<syn::Expr> {
        let value: syn::Expr = input.parse()?;
        input.parse::<syn::Token![,]>()?;
        let pattern = syn::Pat::parse_multi_with_leading_vert(input)?;
        let guard = input
            .parse::<Option<syn::Token![if]>>()?
            .map(|_| input.parse::<syn::Expr>())
            .transpose()?
            .map(|guard| quote::quote! { if #guard });
        input.parse::<Option<syn::Token![,]>>()?;
        Ok(syn::parse_quote! { match #value { #pattern #guard => true, _ => (false) } })
    };
    parse.parse2(call.tokens.clone()).ok()
}

/// Whether `choice` is what [`as_match`] makes, which its parentheses tell from a written `match`.
pub(crate) fn is_from_matches(choice: &syn::ExprMatch) -> bool {
    matches!(choice.arms.as_slice(), [_, rest] if matches!(*rest.body, syn::Expr::Paren(_)))
}

fn string_literal(expr: &syn::Expr) -> Option<&syn::LitStr> {
    match expr {
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(literal),
            ..
        }) => Some(literal),
        _ => None,
    }
}

/// Every `{name}` / `{name:spec}` capture of a format string, once each, in order. Escapes
/// (`{{`/`}}`) and positional placeholders (`{}`, `{0}`) name nothing. The width and the precision
/// of a placeholder (`{:>width$.digits$}`) are captures too.
pub(crate) fn inline_names(format: &str) -> Vec<String> {
    fn is_name(name: &str) -> bool {
        name.starts_with(|first: char| first.is_alphabetic() || first == '_')
            && name.chars().all(|c| c.is_alphanumeric() || c == '_')
    }
    let mut names: Vec<String> = Vec::new();
    let mut rest = format;
    while let Some(open) = rest.find('{') {
        rest = &rest[open + 1..];
        if let Some(escaped) = rest.strip_prefix('{') {
            rest = escaped;
            continue;
        }
        let close = rest.find('}').unwrap_or(rest.len());
        let (name, spec) = rest[..close]
            .split_once(':')
            .unwrap_or((&rest[..close], ""));
        let counts = spec.match_indices('$').map(|(end, _)| {
            let start = spec[..end]
                .rfind(|c: char| !c.is_alphanumeric() && c != '_')
                .map_or(0, |before| {
                    before + spec[before..].chars().next().map_or(1, char::len_utf8)
                });
            &spec[start..end]
        });
        for name in std::iter::once(name.trim()).chain(counts) {
            if is_name(name) && !names.iter().any(|known| known == name) {
                names.push(name.to_string());
            }
        }
        rest = rest.get(close + 1..).unwrap_or("");
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_named_captures_are_found() {
        assert_eq!(inline_names("{volume}%"), ["volume"]);
        assert_eq!(inline_names("{{literal}} and {field:>5}"), ["field"]);
        assert_eq!(inline_names("{} and {0} but not {field}"), ["field"]);
        assert_eq!(inline_names("{field} twice: {field}"), ["field"]);
        assert_eq!(
            inline_names("{x:>width$.digits$}"),
            ["x", "width", "digits"]
        );
        assert!(inline_names("no placeholders }} {").is_empty());
    }

    #[test]
    fn the_format_string_is_found_where_each_macro_has_it() {
        for (source, expected) in [
            ("format!(\"{a}\")", vec!["a"]),
            ("println!(\"{a} {b}\", b = 1)", vec!["a"]),
            ("write!(out, \"{a}\")", vec!["a"]),
            ("assert!(a > 0, \"{a}\")", vec!["a"]),
            ("debug_assert_eq!(a, b, \"{c}\")", vec!["c"]),
            ("dbg!(\"{a}\")", vec![]),
            ("vec![\"{a}\"]", vec![]),
        ] {
            let call: syn::ExprMacro = syn::parse_str(source).expect(source);
            let arguments = arguments(&call.mac).expect(source);
            assert_eq!(captured_names(&call.mac, &arguments), expected, "{source}");
        }
    }

    #[test]
    fn matches_reads_as_its_match() {
        let call: syn::ExprMacro =
            syn::parse_str("matches!(m, Some(k) | Ok(k) if k > 2,)").unwrap();
        let expected: syn::Expr =
            syn::parse_str("match m { Some(k) | Ok(k) if k > 2 => true, _ => (false) }").unwrap();
        assert_eq!(as_match(&call.mac), Some(expected));
        let other: syn::ExprMacro = syn::parse_str("my_matches!(m, k)").unwrap();
        assert!(as_match(&other.mac).is_none());
        assert!(arguments(&other.mac).is_none());
    }
}
