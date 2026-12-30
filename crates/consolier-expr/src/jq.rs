use jaq_core::load::{Arena, File, Loader};
use jaq_core::{Compiler, Ctx, RcIter};
use jaq_json::Val;

/// Compile a jq program, reporting the first problem readably.
pub fn jq_check(src: &str) -> Result<(), String> {
    with_filter(src, |_| Ok(()))
}

/// Compile and run a jq program over one input, collecting all outputs.
pub fn jq_eval(src: &str, input: &serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let input = input.clone();
    with_filter(src, move |filter| {
        let inputs = RcIter::new(core::iter::empty());
        filter
            .run((Ctx::new([], &inputs), Val::from(input)))
            .map(|r| {
                r.map(serde_json::Value::from)
                    .map_err(|e| explain(e.to_string()))
            })
            .collect()
    })
}

/// Unlike the usual jq, the engine refuses to read from null. Its own words for
/// that do not help to find what is wrong.
fn explain(error: String) -> String {
    match error.as_str() {
        "cannot use null as iterable (array or object)" => {
            "read a field or items of a missing value (null); \
             where it may be missing, write `.a.b? // null` or `.a[]?`"
                .into()
        }
        _ => error,
    }
}

fn with_filter<T>(
    src: &str,
    f: impl FnOnce(&jaq_core::Filter<jaq_core::Native<Val>>) -> Result<T, String>,
) -> Result<T, String> {
    let arena = Arena::default();
    let loader = Loader::new(jaq_std::defs().chain(jaq_json::defs()));
    let modules = loader
        .load(
            &arena,
            File {
                path: (),
                code: src,
            },
        )
        .map_err(|errs| format_load_errors(src, errs))?;
    let filter = Compiler::default()
        .with_funs(jaq_std::funs().chain(jaq_json::funs()))
        .compile(modules)
        .map_err(|errs| format_compile_errors(src, errs))?;
    f(&filter)
}

fn found(token: &str) -> String {
    let token = token.trim();
    if token.is_empty() {
        "end of input".into()
    } else {
        let shown: String = token.chars().take(24).collect();
        format!("`{shown}`")
    }
}

fn format_load_errors(src: &str, errs: jaq_core::load::Errors<&str, ()>) -> String {
    use jaq_core::load::Error;
    let mut msgs = Vec::new();
    for (_, err) in errs {
        match err {
            Error::Io(pairs) => {
                for (path, e) in pairs {
                    msgs.push(format!("{path}: {e}"));
                }
            }
            Error::Lex(pairs) => {
                for (expect, tok) in pairs {
                    msgs.push(format!(
                        "expected {}, found {}",
                        expect.as_str(),
                        found(tok)
                    ));
                }
            }
            Error::Parse(pairs) => {
                for (expect, tok) in pairs {
                    msgs.push(format!(
                        "expected {}, found {}",
                        expect.as_str(),
                        found(tok)
                    ));
                }
            }
        }
    }
    format!("jq: {} — in `{src}`", msgs.join("; "))
}

fn format_compile_errors(src: &str, errs: jaq_core::compile::Errors<&str, ()>) -> String {
    let mut msgs = Vec::new();
    for (_, errors) in errs {
        for (name, undefined) in errors {
            msgs.push(format!("undefined {} `{name}`", undefined.as_str()));
        }
    }
    format!(
        "jq: {} — in `{src}` (hint: fields of the run context are accessed as `.steps.x`, `.params.y`)",
        msgs.join("; ")
    )
}
