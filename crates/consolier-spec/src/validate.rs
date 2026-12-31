use std::collections::HashSet;

use serde_json::Value;

use crate::load::Deck;
use crate::model::{
    Action, ExecCall, K8sOp, KubernetesCall, LayoutNode, ParamType, Procedure, Step, View, Widget,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: Severity,
    /// Where in the deck: "services.yaml: view Units" style.
    pub context: String,
    pub message: String,
}

impl Diagnostic {
    fn error(context: impl Into<String>, message: impl Into<String>) -> Self {
        Diagnostic {
            severity: Severity::Error,
            context: context.into(),
            message: message.into(),
        }
    }
    fn warning(context: impl Into<String>, message: impl Into<String>) -> Self {
        Diagnostic {
            severity: Severity::Warning,
            context: context.into(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sev = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        write!(f, "{sev}: {}: {}", self.context, self.message)
    }
}

/// Warns about a setting that is accepted, but that nothing reads.
fn no_effect(setting: &str, is_set: bool, ctx: &str, diags: &mut Vec<Diagnostic>) {
    if is_set {
        let message = format!("`{setting}` has no effect yet");
        diags.push(Diagnostic::warning(ctx, message));
    }
}

fn no_effect_in_call(
    exec: Option<&ExecCall>,
    kubernetes: Option<&KubernetesCall>,
    ctx: &str,
    diags: &mut Vec<Diagnostic>,
) {
    no_effect("pty", exec.is_some_and(|c| c.pty), ctx, diags);
    no_effect("follow", kubernetes.is_some_and(|c| c.follow), ctx, diags);
    if kubernetes.is_some_and(|c| c.op == K8sOp::Watch) {
        let message = "`op: watch` does not work yet: it always fails";
        diags.push(Diagnostic::warning(ctx, message));
    }
}

/// Structural and referential checks. Expression checks (jq, templates) live in
/// `consolier-expr`; run both.
pub fn validate(deck: &Deck) -> Vec<Diagnostic> {
    let mut diags = Vec::new();

    let base = deck.meta.theme.as_ref().and_then(|t| t.base.as_ref());
    let has_keymap = !deck.meta.keymap.is_empty();
    no_effect("keymap", has_keymap, "deck.yaml", &mut diags);
    no_effect("theme.base", base.is_some(), "deck.yaml", &mut diags);

    // Unique section paths.
    let mut section_paths = HashSet::new();
    for ls in &deck.sections {
        let path = normalized_section(&ls.section.section);
        if !section_paths.insert(path.clone()) {
            diags.push(Diagnostic::error(
                ls.file.display().to_string(),
                format!("duplicate section path {path:?}"),
            ));
        }
    }

    // Globally unique procedure names (actions and `consolier run` address them by name).
    let mut proc_names = HashSet::new();
    for ls in &deck.sections {
        for p in &ls.section.procedures {
            if !proc_names.insert(p.name.clone()) {
                diags.push(Diagnostic::error(
                    format!("{}: procedure {}", ls.file.display(), p.name),
                    "duplicate procedure name (names are deck-global)",
                ));
            }
        }
    }

    for ls in &deck.sections {
        let file = ls.file.display().to_string();
        no_effect("icon", ls.section.icon.is_some(), &file, &mut diags);

        let mut view_names = HashSet::new();
        for v in &ls.section.views {
            let ctx = format!("{file}: view {}", v.name);
            if !view_names.insert(v.name.clone()) {
                diags.push(Diagnostic::error(&ctx, "duplicate view name in section"));
            }
            validate_view(deck, v, &ctx, &proc_names, &mut diags);
        }

        for p in &ls.section.procedures {
            let ctx = format!("{file}: procedure {}", p.name);
            validate_procedure(deck, p, &ctx, &mut diags);
        }
    }

    // Profiles must be objects (they deep-merge).
    for (name, value) in &deck.meta.profiles {
        if !value.is_object() {
            diags.push(Diagnostic::error(
                format!("deck.yaml: profile {name}"),
                "a profile must be a mapping",
            ));
        }
    }

    diags
}

fn normalized_section(path: &str) -> String {
    path.split('/')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" / ")
}

fn validate_view(
    deck: &Deck,
    view: &View,
    ctx: &str,
    proc_names: &HashSet<String>,
    diags: &mut Vec<Diagnostic>,
) {
    if view.sources.is_empty() {
        diags.push(Diagnostic::error(ctx, "a view needs at least one source"));
    }
    for (name, call) in &view.sources {
        let kinds = call.call_kinds();
        if kinds.len() != 1 {
            diags.push(Diagnostic::error(
                format!("{ctx}: source {name}"),
                format!("exactly one connector call expected, found {kinds:?}"),
            ));
        }
        check_conn_ref(
            deck,
            call.conn_ref(),
            &format!("{ctx}: source {name}"),
            diags,
        );
        let ctx = format!("{ctx}: source {name}");
        no_effect_in_call(call.exec.as_ref(), call.kubernetes.as_ref(), &ctx, diags);
    }

    let source_names: HashSet<&str> = view.sources.keys().map(String::as_str).collect();
    validate_layout(&view.layout, &source_names, ctx, diags);

    for (i, a) in view.actions.iter().enumerate() {
        // A warning, as the rest of the deck works.
        if let Some(why) = unreachable_action(&view.actions, i) {
            diags.push(Diagnostic::warning(
                format!("{ctx}: action {}", a.key),
                format!("never runs: {why}"),
            ));
        }
        if !proc_names.contains(&a.run) {
            diags.push(Diagnostic::error(
                format!("{ctx}: action {}", a.key),
                format!("unknown procedure {:?}", a.run),
            ));
        }
    }
}

/// Why the key of the action at `index` never runs it, if it does not.
pub fn unreachable_action(actions: &[Action], index: usize) -> Option<String> {
    let key = &actions.get(index)?.key;
    let does = match key.as_str() {
        "j" => "moves down",
        "k" => "moves up",
        "q" => "goes back",
        "?" => "shows the keys",
        _ if key.chars().count() != 1 => {
            return Some(format!("the key has to be one character, not {key:?}"));
        }
        _ if actions[..index].iter().any(|a| a.key == *key) => {
            return Some(format!(
                "an earlier action of this view has the key {key:?}"
            ));
        }
        _ => return None,
    };
    Some(format!("{key:?} always {does}"))
}

fn validate_layout(
    node: &LayoutNode,
    sources: &HashSet<&str>,
    ctx: &str,
    diags: &mut Vec<Diagnostic>,
) {
    match (&node.widget, node.children.is_empty()) {
        (Some(_), false) => diags.push(Diagnostic::error(
            ctx,
            "a layout node has either a widget or children, not both",
        )),
        (None, true) => diags.push(Diagnostic::error(
            ctx,
            "a layout node needs a widget or children",
        )),
        _ => {}
    }
    if let Some(w) = &node.widget {
        for from in widget_from_exprs(w) {
            check_from(from, sources, "source", ctx, diags);
        }
        let follows = matches!(w, Widget::Log { follow: true, .. });
        no_effect("follow", follows, ctx, diags);
        if let Widget::Tabs { tabs } = w {
            for t in tabs {
                validate_layout(&t.layout, sources, &format!("{ctx}: tab {}", t.name), diags);
            }
        }
    }
    for child in &node.children {
        validate_layout(child, sources, ctx, diags);
    }
}

/// The widgets a procedure's `output` can show. The others need a history or
/// settings that `output` does not have.
pub const OUTPUT_WIDGETS: [&str; 7] = [
    "table", "keyvalue", "log", "text", "markdown", "tree", "gauge",
];

/// The `from` binding expressions of a widget.
pub fn widget_from_exprs(w: &Widget) -> Vec<&str> {
    match w {
        Widget::Table { from, .. }
        | Widget::Keyvalue { from }
        | Widget::Log { from, .. }
        | Widget::Gauge { from, .. }
        | Widget::Sparkline { from, .. }
        | Widget::Chart { from, .. }
        | Widget::Tree { from } => vec![from],
        Widget::Text { from, .. } | Widget::Markdown { from, .. } => {
            from.as_deref().into_iter().collect()
        }
        Widget::Status { .. } | Widget::Tabs { .. } => vec![],
    }
}

/// `from` grammar: `name [| jq]`. Checks the name half; jq is checked in consolier-expr.
fn check_from(
    expr: &str,
    names: &HashSet<&str>,
    what: &str,
    ctx: &str,
    diags: &mut Vec<Diagnostic>,
) {
    let name = expr.split('|').next().unwrap_or("").trim();
    if !names.contains(name) {
        diags.push(Diagnostic::error(
            ctx,
            format!("`from: {expr}` references unknown {what} {name:?}"),
        ));
    }
}

fn validate_procedure(deck: &Deck, p: &Procedure, ctx: &str, diags: &mut Vec<Diagnostic>) {
    if p.steps.is_empty() {
        diags.push(Diagnostic::error(
            ctx,
            "a procedure needs at least one step",
        ));
    }
    // Docs render in menus and forms; their absence is an operator-facing gap.
    if p.doc.is_none() {
        diags.push(Diagnostic::warning(
            ctx,
            "no `doc:` — the menu shows nothing about it",
        ));
    }
    for param in &p.params {
        if param.doc.is_none() {
            diags.push(Diagnostic::warning(
                ctx,
                format!(
                    "param {:?} has no `doc:` — the form cannot explain it",
                    param.name
                ),
            ));
        }
    }

    let mut param_names = HashSet::new();
    for param in &p.params {
        if !param_names.insert(param.name.clone()) {
            diags.push(Diagnostic::error(
                ctx,
                format!("duplicate param {:?}", param.name),
            ));
        }
        if let Some(pattern) = &param.pattern
            && let Err(e) = regex_lite::Regex::new(pattern)
        {
            diags.push(Diagnostic::error(
                ctx,
                format!("param {:?}: invalid pattern {pattern:?}: {e}", param.name),
            ));
        }
        // A bare number/bool as a secret default would sit unmaskable in
        // reports and history (redaction is substring-based on strings).
        if param.kind == ParamType::Secret
            && let Some(default) = &param.default
            && !matches!(default, Value::String(_))
        {
            diags.push(Diagnostic::error(
                ctx,
                format!(
                    "param {:?}: secret defaults must be strings (quote the value)",
                    param.name
                ),
            ));
        }
        if let Some(call) = &param.choices_from {
            let kinds = call.call_kinds();
            if kinds.len() != 1 {
                diags.push(Diagnostic::error(
                    ctx,
                    format!(
                        "param {:?}: choices_from expects exactly one connector call, found {kinds:?}",
                        param.name
                    ),
                ));
            }
            check_conn_ref(
                deck,
                call.conn_ref(),
                &format!("{ctx}: param {}", param.name),
                diags,
            );
            let ctx = format!("{ctx}: param {}", param.name);
            no_effect_in_call(call.exec.as_ref(), call.kubernetes.as_ref(), &ctx, diags);
        }
        use crate::model::ParamType::{Choice, Multichoice};
        if matches!(param.kind, Choice | Multichoice)
            && param.choices.is_empty()
            && param.choices_from.is_none()
        {
            diags.push(Diagnostic::error(
                ctx,
                format!("param {:?} needs `choices` or `choices_from`", param.name),
            ));
        }
    }

    let mut step_ids = HashSet::new();
    for (i, step) in p.steps.iter().enumerate() {
        let sctx = match &step.id {
            Some(id) => format!("{ctx}: step {id}"),
            None => format!("{ctx}: step #{}", i + 1),
        };
        if let Some(id) = &step.id
            && !step_ids.insert(id.clone())
        {
            diags.push(Diagnostic::error(&sctx, "duplicate step id"));
        }
        validate_step(deck, step, &sctx, diags);
    }

    let ids: HashSet<&str> = p.steps.iter().filter_map(|s| s.id.as_deref()).collect();
    for out in &p.output {
        let ctx = format!("{ctx}: output");
        check_from(&out.from, &ids, "step id", &ctx, diags);
        if !OUTPUT_WIDGETS.contains(&out.widget.as_str()) {
            let known = OUTPUT_WIDGETS.join(", ");
            diags.push(Diagnostic::warning(
                ctx,
                format!(
                    "widget {:?} cannot be shown here; use one of: {known}",
                    out.widget
                ),
            ));
        }
    }
    if let Some(req) = &p.requires {
        for c in &req.connections {
            if !deck.meta.connections.contains_key(c) {
                diags.push(Diagnostic::error(
                    ctx,
                    format!("requires unknown connection {c:?}"),
                ));
            }
        }
    }
}

fn validate_step(deck: &Deck, step: &Step, ctx: &str, diags: &mut Vec<Diagnostic>) {
    let kinds = step.call_kinds();
    if kinds.len() > 1 {
        diags.push(Diagnostic::error(
            ctx,
            format!("at most one connector call per step, found {kinds:?}"),
        ));
    }
    if kinds.is_empty() && step.assert.is_none() {
        diags.push(Diagnostic::error(
            ctx,
            "a step needs a connector call or an assert",
        ));
    }
    if step.until.is_some() && step.retry.is_none() {
        diags.push(Diagnostic::error(ctx, "`until` requires `retry`"));
    }
    if step.until.is_some() && kinds.is_empty() {
        diags.push(Diagnostic::error(ctx, "`until` requires a connector call"));
    }
    check_conn_ref(deck, step.conn_ref(), ctx, diags);
    no_effect_in_call(step.exec.as_ref(), step.kubernetes.as_ref(), ctx, diags);
    no_effect("capture", !step.capture, ctx, diags);
    no_effect("parallel", step.parallel.is_some(), ctx, diags);
}

fn check_conn_ref(deck: &Deck, conn: Option<&str>, ctx: &str, diags: &mut Vec<Diagnostic>) {
    if let Some(conn) = conn
        && !deck.meta.connections.contains_key(conn)
    {
        diags.push(Diagnostic::error(
            ctx,
            format!("unknown connection {conn:?} (declare it in deck.yaml `connections`)"),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::LoadedSection;
    use serde_json::json;

    fn deck_with_procedure(procedure: serde_json::Value) -> Deck {
        Deck {
            root: "/dev/null".into(),
            meta: serde_json::from_value(json!({"name": "t"})).unwrap(),
            sections: vec![LoadedSection {
                file: "test.yaml".into(),
                section: serde_json::from_value(json!({
                    "section": "S",
                    "procedures": [procedure]
                }))
                .unwrap(),
            }],
        }
    }

    fn secret_default_diagnostics(default: serde_json::Value) -> Vec<Diagnostic> {
        let deck = deck_with_procedure(json!({
            "name": "p1",
            "doc": "d",
            "params": [{"name": "code", "type": "secret", "doc": "c", "default": default}],
            "steps": [{"exec": {"cmd": ["true"]}}]
        }));
        validate(&deck)
            .into_iter()
            .filter(|d| d.severity == Severity::Error && d.message.contains("secret"))
            .collect()
    }

    fn output_diagnostics(widget: &str) -> Vec<Diagnostic> {
        validate(&deck_with_procedure(json!({
            "name": "p1",
            "doc": "d",
            "steps": [{"id": "s", "exec": {"cmd": ["true"]}}],
            "output": [{"widget": widget, "from": "s"}]
        })))
    }

    /// Of a view with one action per key, all for the procedure `p1`.
    fn action_diagnostics(keys: &[&str]) -> Vec<String> {
        let actions: Vec<_> = keys
            .iter()
            .map(|key| json!({"key": key, "run": "p1"}))
            .collect();
        let mut deck = deck_with_procedure(json!({
            "name": "p1",
            "doc": "d",
            "steps": [{"exec": {"cmd": ["true"]}}]
        }));
        deck.sections[0].section.views = vec![
            serde_json::from_value(json!({
                "name": "V",
                "sources": {"a": {"exec": {"cmd": ["true"]}}},
                "layout": {"widget": {"type": "log", "from": "a"}},
                "actions": actions,
            }))
            .unwrap(),
        ];
        validate(&deck).iter().map(Diagnostic::to_string).collect()
    }

    #[test]
    fn action_on_a_key_that_always_does_something_else_is_a_warning() {
        let warning = |key: &str, does: &str| {
            format!("warning: test.yaml: view V: action {key}: never runs: {key:?} always {does}")
        };
        let expected = [
            warning("j", "moves down"),
            warning("k", "moves up"),
            warning("q", "goes back"),
            warning("?", "shows the keys"),
        ];
        assert_eq!(action_diagnostics(&["j", "k", "q", "?"]), expected);
    }

    #[test]
    fn action_on_more_or_less_than_one_character_is_a_warning() {
        for key in ["enter", "F5", "ctrl+x", ""] {
            let expected = format!(
                "warning: test.yaml: view V: action {key}: never runs: the key has to be one \
                 character, not {key:?}"
            );
            assert_eq!(action_diagnostics(&[key]), [expected]);
        }
    }

    #[test]
    fn second_action_on_a_key_is_a_warning() {
        let expected = "warning: test.yaml: view V: action x: never runs: an earlier action of \
                        this view has the key \"x\"";
        assert_eq!(action_diagnostics(&["x", "a", "x"]), [expected]);
    }

    #[test]
    fn action_on_a_key_it_can_have_is_accepted() {
        let keys = ["x", "X", "r", "/", "s", "S", "1", "é", " "];
        assert_eq!(action_diagnostics(&keys), [""; 0]);
    }

    /// Of a deck that has every setting without an effect, set to these.
    fn unused_diagnostics(on: bool) -> Vec<String> {
        let op = if on { "watch" } else { "logs" };
        let exec = json!({"cmd": ["true"], "pty": on});
        let section = json!({
            "section": "S",
            "icon": on.then_some("x"),
            "views": [{
                "name": "V",
                "sources": {"a": {"exec": exec}, "b": {"kubernetes": {"op": op, "follow": on}}},
                "layout": {"widget": {"type": "tabs", "tabs": [
                    {"name": "T", "layout": {"widget": {"type": "log", "from": "a", "follow": on}}},
                ]}},
            }],
            "procedures": [{
                "name": "p1",
                "doc": "d",
                "params": [{"name": "n", "doc": "d", "choices_from": {"exec": exec}}],
                "steps": [{
                    "id": "s",
                    "for_each": "1, 2",
                    "exec": exec,
                    "capture": !on,
                    "parallel": on.then_some(3),
                }],
            }],
        });
        let meta = json!({
            "name": "t",
            "keymap": if on { json!({"quit": "x"}) } else { json!({}) },
            "theme": {"base": on.then_some("light"), "palette": {"ok": "green"}},
        });
        let deck = Deck {
            root: "/dev/null".into(),
            meta: serde_json::from_value(meta).unwrap(),
            sections: vec![LoadedSection {
                file: "test.yaml".into(),
                section: serde_json::from_value(section).unwrap(),
            }],
        };
        validate(&deck).iter().map(Diagnostic::to_string).collect()
    }

    #[test]
    fn setting_without_an_effect_is_a_warning() {
        let expected = [
            "warning: deck.yaml: `keymap` has no effect yet",
            "warning: deck.yaml: `theme.base` has no effect yet",
            "warning: test.yaml: `icon` has no effect yet",
            "warning: test.yaml: view V: source a: `pty` has no effect yet",
            "warning: test.yaml: view V: source b: `follow` has no effect yet",
            "warning: test.yaml: view V: source b: `op: watch` does not work yet: it always fails",
            "warning: test.yaml: view V: tab T: `follow` has no effect yet",
            "warning: test.yaml: procedure p1: param n: `pty` has no effect yet",
            "warning: test.yaml: procedure p1: step s: `pty` has no effect yet",
            "warning: test.yaml: procedure p1: step s: `capture` has no effect yet",
            "warning: test.yaml: procedure p1: step s: `parallel` has no effect yet",
        ];
        assert_eq!(unused_diagnostics(true), expected);
    }

    #[test]
    fn setting_that_asks_for_what_happens_anyway_is_accepted() {
        assert_eq!(unused_diagnostics(false), [""; 0]);
    }

    #[test]
    fn output_widget_that_cannot_be_shown_is_a_warning() {
        // Not an error: these decks were accepted before, and still run.
        let severities: Vec<_> = output_diagnostics("chart")
            .iter()
            .map(|d| d.severity)
            .collect();
        assert_eq!(severities, [Severity::Warning]);
    }

    #[test]
    fn output_widget_that_can_be_shown_is_accepted() {
        assert!(output_diagnostics("table").is_empty());
    }

    #[test]
    fn secret_param_default_must_be_a_string() {
        // A numeric default would sit in reports/history as a bare JSON
        // number that substring redaction cannot mask.
        let diags = secret_default_diagnostics(json!(987654321));
        assert_eq!(
            diags.len(),
            1,
            "expected one secret-default error, got {diags:?}"
        );
        assert!(
            diags[0].message.contains("default"),
            "message should name the default: {}",
            diags[0].message
        );
    }

    #[test]
    fn secret_param_string_default_is_accepted() {
        let diags = secret_default_diagnostics(json!("hunter2hunter"));
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
    }
}
