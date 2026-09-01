use consolier_spec::{Deck, Diagnostic, Severity, Widget, widget_from_exprs};

use crate::template::{is_template, template_check};
use crate::{from_check, jq_check};

fn error(context: String, message: String) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        context,
        message,
    }
}

/// Compile-check every jq expression and every templated string in the deck.
/// Complements `consolier_spec::validate` (structural checks).
pub fn check_deck(deck: &Deck) -> Vec<Diagnostic> {
    let mut diags = Vec::new();

    for ls in &deck.sections {
        let file = ls.file.display().to_string();

        for v in &ls.section.views {
            let ctx = format!("{file}: view {}", v.name);
            for (name, call) in &v.sources {
                if let Some(transform) = &call.transform
                    && let Err(e) = jq_check(transform)
                {
                    diags.push(error(format!("{ctx}: source {name}: transform"), e));
                }
            }
            walk_layout(&v.layout, &ctx, &mut diags);
            // Templated strings anywhere in the view (source calls, action params, ...).
            check_templates_in(
                &serde_json::to_value(v).unwrap_or_default(),
                &ctx,
                &mut diags,
            );
        }

        for p in &ls.section.procedures {
            let ctx = format!("{file}: procedure {}", p.name);
            for param in &p.params {
                if let Some(transform) = param
                    .choices_from
                    .as_ref()
                    .and_then(|c| c.transform.as_ref())
                    && let Err(e) = jq_check(transform)
                {
                    diags.push(error(
                        format!("{ctx}: param {}: choices_from transform", param.name),
                        e,
                    ));
                }
            }
            for (i, step) in p.steps.iter().enumerate() {
                let sctx = match &step.id {
                    Some(id) => format!("{ctx}: step {id}"),
                    None => format!("{ctx}: step #{}", i + 1),
                };
                for (what, expr) in [
                    ("transform", &step.transform),
                    ("when", &step.when),
                    ("for_each", &step.for_each),
                    ("until", &step.until),
                    ("assert", &step.assert),
                ] {
                    if let Some(expr) = expr
                        && let Err(e) = jq_check(expr)
                    {
                        diags.push(error(format!("{sctx}: {what}"), e));
                    }
                }
            }
            for out in &p.output {
                if let Err(e) = from_check(&out.from) {
                    diags.push(error(format!("{ctx}: output"), e));
                }
            }
            check_templates_in(
                &serde_json::to_value(p).unwrap_or_default(),
                &ctx,
                &mut diags,
            );
        }
    }

    diags
}

fn walk_layout(node: &consolier_spec::LayoutNode, ctx: &str, diags: &mut Vec<Diagnostic>) {
    if let Some(w) = &node.widget {
        for from in widget_from_exprs(w) {
            if let Err(e) = from_check(from) {
                diags.push(error(ctx.to_string(), e));
            }
        }
        match w {
            Widget::Table {
                highlight: Some(h), ..
            } => {
                if let Err(e) = jq_check(&h.when) {
                    diags.push(error(format!("{ctx}: highlight"), e));
                }
            }
            Widget::Status { assert, .. } => {
                if let Err(e) = jq_check(assert) {
                    diags.push(error(format!("{ctx}: status assert"), e));
                }
            }
            Widget::Tabs { tabs } => {
                for t in tabs {
                    walk_layout(&t.layout, &format!("{ctx}: tab {}", t.name), diags);
                }
            }
            _ => {}
        }
    }
    for child in &node.children {
        walk_layout(child, ctx, diags);
    }
}

/// Walk every string in a serialized spec node; parse-check the templated ones.
fn check_templates_in(value: &serde_json::Value, ctx: &str, diags: &mut Vec<Diagnostic>) {
    match value {
        serde_json::Value::String(s) if is_template(s) => {
            if let Err(e) = template_check(s) {
                diags.push(error(ctx.to_string(), format!("template {s:?}: {e}")));
            }
        }
        serde_json::Value::Array(items) => {
            for i in items {
                check_templates_in(i, ctx, diags);
            }
        }
        serde_json::Value::Object(map) => {
            for v in map.values() {
                check_templates_in(v, ctx, diags);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use crate::{from_check, jq_check, jq_eval, template_check, template_render};

    #[test]
    fn jq_check_accepts_valid_and_rejects_invalid() {
        assert!(jq_check(".steps.state.stdout | test(\"active\")").is_ok());
        assert!(jq_check(". |").is_err());
        assert!(jq_check("nosuchfunc").is_err());
    }

    #[test]
    fn jq_eval_runs() {
        let input = serde_json::json!({"steps": {"a": {"exit_code": 0}}});
        let out = jq_eval(".steps.a.exit_code == 0", &input).unwrap();
        assert_eq!(out, vec![serde_json::json!(true)]);
    }

    #[test]
    fn from_expressions_bind_selected() {
        assert!(from_check("units").is_ok());
        assert!(from_check("units | .[$selected]").is_ok());
        assert!(from_check("units | .[").is_err());
    }

    #[test]
    fn templates_render() {
        assert!(template_check("restart {{ params.unit }}").is_ok());
        assert!(template_check("{{ unclosed").is_err());
        let ctx = serde_json::json!({"params": {"unit": "sshd"}});
        assert_eq!(
            template_render("restart {{ params.unit }}", &ctx).unwrap(),
            "restart sshd"
        );
    }
}
