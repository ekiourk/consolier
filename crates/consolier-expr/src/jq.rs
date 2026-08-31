use jaq_core::load::{Arena, File, Loader};
use jaq_core::{Compiler, Ctx, RcIter};
use jaq_json::Val;

/// Compile a jq program, reporting the first problem.
pub fn jq_check(src: &str) -> Result<(), String> {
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
        .map_err(|errs| format_load_errors(src, &errs))?;
    Compiler::default()
        .with_funs(jaq_std::funs().chain(jaq_json::funs()))
        .compile(modules)
        .map(|_| ())
        .map_err(|errs| format_compile_errors(src, &errs))
}

/// Compile and run a jq program over one input, collecting all outputs.
pub fn jq_eval(src: &str, input: &serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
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
        .map_err(|errs| format_load_errors(src, &errs))?;
    let filter = Compiler::default()
        .with_funs(jaq_std::funs().chain(jaq_json::funs()))
        .compile(modules)
        .map_err(|errs| format_compile_errors(src, &errs))?;

    let inputs = RcIter::new(core::iter::empty());
    filter
        .run((Ctx::new([], &inputs), Val::from(input.clone())))
        .map(|r| r.map(serde_json::Value::from).map_err(|e| e.to_string()))
        .collect()
}

fn format_load_errors<E: std::fmt::Debug>(src: &str, errs: &E) -> String {
    format!("jq parse error in {src:?}: {errs:?}")
}

fn format_compile_errors<E: std::fmt::Debug>(src: &str, errs: &E) -> String {
    format!("jq compile error in {src:?}: {errs:?}")
}
