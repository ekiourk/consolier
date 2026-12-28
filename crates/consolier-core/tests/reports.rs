//! Exported reports must survive whatever text a command prints.

use std::time::Duration;

use consolier_core::{
    Report, SectionReport, StepReport, Verdict, section_to_markdown, to_junit, to_markdown,
};
use serde_json::{Value, json};

fn report(message: Option<&str>, result: Value) -> Report {
    Report {
        procedure: "deploy".into(),
        verdict: Verdict::Fail,
        steps: vec![StepReport {
            index: 0,
            id: Some("s".into()),
            verdict: Verdict::Fail,
            message: message.map(String::from),
            duration: Duration::ZERO,
            result,
        }],
        duration: Duration::ZERO,
        params: Value::Null,
    }
}

/// A section run with one procedure that failed with this message.
fn section(message: &str) -> SectionReport {
    SectionReport {
        section: "Services".into(),
        verdict: Verdict::Fail,
        reports: vec![report(Some(message), Value::Null)],
        duration: Duration::ZERO,
    }
}

fn junit(message: &str) -> String {
    to_junit(&section(message))
}

#[test]
fn markdown_cuts_a_long_result_before_a_character_that_crosses_the_limit() {
    // As JSON: one quote byte, then 2 bytes per character. The 4000-byte
    // limit falls inside the 2000th character, so 1999 are kept.
    let text = to_markdown(&report(None, json!("é".repeat(3000))));
    let kept = "é".repeat(1999);
    assert!(text.contains(&format!("```json\n\"{kept}\n… (truncated)\n```")));
}

#[test]
fn markdown_keeps_a_short_result_whole() {
    let text = to_markdown(&report(None, json!("é")));
    assert!(text.contains("```json\n\"é\"\n```"));
}

#[test]
fn junit_replaces_characters_that_xml_forbids() {
    let xml = junit("\u{1b}[31mred\u{0}\u{b}\u{ffff}");
    assert!(
        xml.contains("<failure message=\"\u{fffd}[31mred\u{fffd}\u{fffd}\u{fffd}\">FAIL</failure>")
    );
}

#[test]
fn junit_escapes_markup_and_keeps_other_text() {
    let xml = junit("a < b & \"ç\"\n\tnext 🚀");
    assert!(xml.contains("message=\"a &lt; b &amp; &quot;ç&quot;\n\tnext 🚀\""));
}

#[test]
fn markdown_keeps_a_multi_line_message_in_its_table_row() {
    let text = to_markdown(&report(Some("first\r\nsecond | third\n"), Value::Null));
    assert!(text.contains("\n| 1 | s | FAIL | 0.00s | first<br>second \\| third |\n"));
}

#[test]
fn section_markdown_keeps_a_multi_line_message_in_its_table_row() {
    let text = section_to_markdown(&section("first\nsecond"));
    assert!(text.contains("\n| deploy | FAIL | 0.00s | first<br>second |\n"));
}
