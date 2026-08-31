use std::time::Duration;

use serde_json::Value;

use crate::runner::Verdict;

#[derive(Debug, Clone, serde::Serialize)]
pub struct StepReport {
    pub index: usize,
    pub id: Option<String>,
    pub verdict: Verdict,
    pub message: Option<String>,
    #[serde(serialize_with = "ser_duration")]
    pub duration: Duration,
    pub result: Value,
}

impl StepReport {
    pub fn skipped(index: usize, id: Option<String>, why: &str) -> Self {
        StepReport {
            index,
            id,
            verdict: Verdict::Skip,
            message: Some(why.into()),
            duration: Duration::ZERO,
            result: Value::Null,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Report {
    pub procedure: String,
    pub verdict: Verdict,
    pub steps: Vec<StepReport>,
    #[serde(serialize_with = "ser_duration")]
    pub duration: Duration,
    pub params: Value,
}

fn ser_duration<S: serde::Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_f64(d.as_secs_f64())
}

/// Exit code contract: 0 OK/WARN, 1 FAIL, 2 ERROR, 3 all-skipped.
pub fn exit_code(verdict: Verdict) -> u8 {
    match verdict {
        Verdict::Ok | Verdict::Warn => 0,
        Verdict::Fail => 1,
        Verdict::Error => 2,
        Verdict::Skip => 3,
    }
}

const RESULT_CAP: usize = 4000;

/// A paste-ready Markdown report.
pub fn to_markdown(report: &Report) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let _ = writeln!(out, "# {} — {}\n", report.procedure, report.verdict);
    let _ = writeln!(out, "Duration: {:.2}s\n", report.duration.as_secs_f64());
    if report.params.as_object().is_some_and(|m| !m.is_empty()) {
        let _ = writeln!(out, "Params: `{}`\n", report.params);
    }
    let _ = writeln!(out, "| # | step | verdict | duration | message |");
    let _ = writeln!(out, "|---|------|---------|----------|---------|");
    for s in &report.steps {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {:.2}s | {} |",
            s.index + 1,
            s.id.as_deref().unwrap_or("—"),
            s.verdict,
            s.duration.as_secs_f64(),
            s.message.as_deref().unwrap_or("").replace('|', "\\|"),
        );
    }
    for s in &report.steps {
        if s.result.is_null() {
            continue;
        }
        let name =
            s.id.clone()
                .unwrap_or_else(|| format!("step #{}", s.index + 1));
        let mut body = serde_json::to_string_pretty(&s.result).unwrap_or_default();
        if body.len() > RESULT_CAP {
            body.truncate(RESULT_CAP);
            body.push_str("\n… (truncated)");
        }
        let _ = writeln!(
            out,
            "\n<details><summary>{name}</summary>\n\n```json\n{body}\n```\n\n</details>"
        );
    }
    out
}
