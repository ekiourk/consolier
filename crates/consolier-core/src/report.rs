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

pub(crate) fn ser_duration<S: serde::Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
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

impl Report {
    /// Why the verdict is not OK, from the first of the steps that are worst.
    pub fn reason(&self) -> Option<&str> {
        if self.verdict == Verdict::Ok {
            return None;
        }
        let worst = self.steps.iter().map(|s| s.verdict.severity()).max()?;
        let mut worst_steps = self.steps.iter().filter(|s| s.verdict.severity() == worst);
        worst_steps.find_map(|s| s.message.as_deref())
    }
}

const RESULT_CAP: usize = 4000;

/// What the steps say. Several that say the same say it once.
fn messages(report: &Report) -> String {
    let messages = report.steps.iter().filter_map(|s| s.message.as_deref());
    let mut messages: Vec<&str> = messages.collect();
    messages.dedup();
    messages.join("; ")
}

/// Text for one Markdown table cell, which cannot contain a line break.
fn table_cell(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines.join("<br>").replace('|', "\\|")
}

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
            table_cell(s.message.as_deref().unwrap_or("")),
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
            let cut = (0..=RESULT_CAP).rev().find(|i| body.is_char_boundary(*i));
            body.truncate(cut.unwrap_or(0));
            body.push_str("\n… (truncated)");
        }
        let _ = writeln!(
            out,
            "\n<details><summary>{name}</summary>\n\n```json\n{body}\n```\n\n</details>"
        );
    }
    out
}

/// Escape markup, and replace characters XML 1.0 forbids even when escaped
/// (such as the ESC of terminal colours) with U+FFFD: one of them makes the
/// whole file unreadable.
fn xml_escape(s: &str) -> String {
    let forbidden = |c: char| {
        matches!(c, '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}') && !matches!(c, '\t' | '\n' | '\r')
    };
    s.replace(forbidden, "\u{fffd}")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// JUnit XML: one testsuite, one testcase per procedure. CI-friendly.
pub fn to_junit(section: &crate::section::SectionReport) -> String {
    use crate::runner::Verdict;
    use std::fmt::Write;
    let failures = section
        .reports
        .iter()
        .filter(|r| matches!(r.verdict, Verdict::Fail | Verdict::Error))
        .count();
    let skipped = section
        .reports
        .iter()
        .filter(|r| r.verdict == Verdict::Skip)
        .count();
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        "<testsuite name=\"{}\" tests=\"{}\" failures=\"{}\" skipped=\"{}\" time=\"{:.3}\">",
        xml_escape(&section.section),
        section.reports.len(),
        failures,
        skipped,
        section.duration.as_secs_f64(),
    );
    for r in &section.reports {
        let _ = write!(
            out,
            "  <testcase name=\"{}\" classname=\"{}\" time=\"{:.3}\"",
            xml_escape(&r.procedure),
            xml_escape(&section.section),
            r.duration.as_secs_f64(),
        );
        let detail = messages(r);
        match r.verdict {
            Verdict::Fail | Verdict::Error => {
                let _ = writeln!(out, ">");
                let _ = writeln!(
                    out,
                    "    <failure message=\"{}\">{}</failure>",
                    xml_escape(&detail),
                    xml_escape(&r.verdict.to_string()),
                );
                let _ = writeln!(out, "  </testcase>");
            }
            Verdict::Skip => {
                let _ = writeln!(out, ">");
                let _ = writeln!(out, "    <skipped message=\"{}\"/>", xml_escape(&detail));
                let _ = writeln!(out, "  </testcase>");
            }
            _ => {
                let _ = writeln!(out, "/>");
            }
        }
    }
    out.push_str("</testsuite>\n");
    out
}

/// Markdown for a whole section run.
pub fn section_to_markdown(section: &crate::section::SectionReport) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let _ = writeln!(out, "# section {} — {}\n", section.section, section.verdict);
    let _ = writeln!(out, "| procedure | verdict | duration | notes |");
    let _ = writeln!(out, "|-----------|---------|----------|-------|");
    for r in &section.reports {
        let notes = messages(r);
        let _ = writeln!(
            out,
            "| {} | {} | {:.2}s | {} |",
            r.procedure,
            r.verdict,
            r.duration.as_secs_f64(),
            table_cell(&notes),
        );
    }
    for r in &section.reports {
        let _ = writeln!(out, "\n---\n\n{}", to_markdown(r));
    }
    out
}

/// Append a run to `$XDG_STATE_HOME/consolier/runs/` (or `~/.local/state/...`).
pub fn save_history(report: &Report) -> std::io::Result<std::path::PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state"))
        })
        .ok_or_else(|| std::io::Error::other("no HOME"))?;
    let dir = base.join("consolier/runs");
    std::fs::create_dir_all(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("{ts}-{}.json", report.procedure));
    std::fs::write(
        &path,
        serde_json::to_string_pretty(report)?.to_string() + "\n",
    )?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(verdict: Verdict, steps: &[(Verdict, Option<&str>)]) -> Option<String> {
        let step = |(index, (verdict, message)): (usize, &(Verdict, Option<&str>))| StepReport {
            verdict: *verdict,
            message: message.map(String::from),
            ..StepReport::skipped(index, None, "")
        };
        let report = Report {
            procedure: "p".into(),
            verdict,
            steps: steps.iter().enumerate().map(step).collect(),
            duration: Duration::ZERO,
            params: Value::Null,
        };
        report.reason().map(String::from)
    }

    #[test]
    fn reason_is_the_first_of_the_worst_steps() {
        use Verdict::{Error, Fail, Ok, Skip, Warn};
        let steps = [
            (Skip, Some("when is false")),
            (Warn, Some("slow")),
            (Fail, Some("disk is full")),
            (Skip, Some("previous step failed")),
        ];
        assert_eq!(reason(Fail, &steps).as_deref(), Some("disk is full"));
        // The procedure is `warn_only`.
        assert_eq!(reason(Warn, &steps).as_deref(), Some("disk is full"));
        assert_eq!(reason(Warn, &steps[..2]).as_deref(), Some("slow"));
        assert_eq!(reason(Skip, &steps[..1]).as_deref(), Some("when is false"));
        let silent = [(Error, None), (Skip, Some("previous step failed"))];
        assert_eq!(reason(Error, &silent), None);
        assert_eq!(
            reason(Ok, &[(Skip, Some("when is false")), (Ok, Some("fine"))]),
            None
        );
    }
}
