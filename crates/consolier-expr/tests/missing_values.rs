//! Reading from a value that is not there. The usual jq gives null for a
//! field of null; our engine refuses, and has to say so in a helpful way.

use consolier_expr::jq_eval;
use serde_json::{Value, json};

fn error(program: &str, input: Value) -> String {
    jq_eval(program, &input).unwrap_err()
}

#[test]
fn field_of_a_missing_value_explains_what_to_write() {
    let message = error(".state.waiting.reason", json!({"state": {}}));
    assert!(message.contains("missing value (null)"), "{message}");
    assert!(message.contains("`.a.b? // null`"), "{message}");
}

#[test]
fn items_of_a_missing_list_explain_what_to_write() {
    let message = error("[.items[] | .name]", json!({}));
    assert!(message.contains("missing value (null)"), "{message}");
    assert!(message.contains("`.a[]?`"), "{message}");
}

#[test]
fn suggested_expressions_work() {
    let pod = json!({"name": "web"});
    let field = jq_eval("{name, reason: (.waiting.reason? // null)}", &pod);
    assert_eq!(field.unwrap(), [json!({"name": "web", "reason": null})]);
    assert_eq!(jq_eval("[.items[]?]", &pod).unwrap(), [json!([])]);
}

#[test]
fn question_mark_alone_drops_the_whole_object() {
    // Why the message suggests more than a question mark.
    let dropped = jq_eval("{name, reason: .waiting.reason?}", &json!({"name": "web"}));
    assert_eq!(dropped.unwrap(), Vec::<Value>::new());
}

#[test]
fn field_that_is_missing_itself_is_null() {
    assert_eq!(jq_eval(".reason", &json!({})).unwrap(), [json!(null)]);
}

#[test]
fn other_errors_are_unchanged() {
    let message = error(".name.first", json!({"name": "web"}));
    assert_eq!(message, r#"cannot use "web" as iterable (array or object)"#);
    assert_eq!(error(r#"error("sold out")"#, json!(null)), r#""sold out""#);
}
