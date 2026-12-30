//! A program that is compiled once and run on many values.

use consolier_expr::Jq;
use serde_json::json;

#[test]
fn program_gives_each_value_its_own_result() {
    let program = Jq::new(".n > 1").unwrap();
    assert_eq!(program.run(&json!({"n": 1})), Ok(vec![json!(false)]));
    assert_eq!(program.run(&json!({"n": 2})), Ok(vec![json!(true)]));
}

#[test]
fn program_still_works_after_a_value_it_fails_on() {
    let program = Jq::new(".state.ok").unwrap();
    let error = program.run(&json!({})).unwrap_err();
    assert!(error.contains("missing value (null)"), "{error}");
    let good = json!({"state": {"ok": true}});
    assert_eq!(program.run(&good), Ok(vec![json!(true)]));
}

#[test]
fn program_with_a_mistake_is_refused_before_it_runs() {
    let error = Jq::new("nosuchfunc").err().unwrap();
    assert!(error.contains("undefined filter `nosuchfunc`"), "{error}");
}
