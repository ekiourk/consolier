/// Parse-check a minijinja template.
pub fn template_check(src: &str) -> Result<(), String> {
    let env = minijinja::Environment::new();
    env.template_from_str(src)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Render a template against a JSON context (`params`, `steps`, `row`, `item`,
/// `profile`, `env` at runtime).
pub fn template_render(src: &str, ctx: &serde_json::Value) -> Result<String, String> {
    let env = minijinja::Environment::new();
    env.render_str(src, minijinja::Value::from_serialize(ctx))
        .map_err(|e| e.to_string())
}

/// Does this string contain template syntax at all?
pub fn is_template(s: &str) -> bool {
    s.contains("{{") || s.contains("{%")
}
