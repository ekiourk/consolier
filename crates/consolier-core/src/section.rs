use std::time::{Duration, Instant};

use consolier_spec::{Deck, Procedure};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::connector::Registry;
use crate::report::{Report, StepReport};
use crate::runner::{RunEvent, RunOptions, Verdict, run_procedure};
use crate::secrets::Redactor;

#[derive(Debug, Clone)]
pub enum SectionEvent {
    ProcedureStarted {
        index: usize,
        name: String,
    },
    Run(RunEvent),
    ProcedureFinished {
        index: usize,
        verdict: Verdict,
        /// See [`Report::reason`].
        reason: Option<String>,
    },
}

pub struct SectionOptions {
    pub profile: Value,
    /// Destructive procedures are skipped unless explicitly included.
    pub include_destructive: bool,
    pub events: Option<tokio::sync::mpsc::UnboundedSender<SectionEvent>>,
    pub cancel: CancellationToken,
    pub redact: Redactor,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SectionReport {
    pub section: String,
    pub verdict: Verdict,
    pub reports: Vec<Report>,
    #[serde(serialize_with = "crate::report::ser_duration")]
    pub duration: Duration,
}

/// Default-only params; a required param without a default makes the run SKIP.
fn params_from_defaults(procedure: &Procedure) -> Result<Value, String> {
    let mut out = serde_json::Map::new();
    for p in &procedure.params {
        match &p.default {
            Some(d) => {
                out.insert(p.name.clone(), d.clone());
            }
            None if p.required => {
                return Err(format!("required param {:?} has no default", p.name));
            }
            None => {
                out.insert(p.name.clone(), Value::Null);
            }
        }
    }
    Ok(Value::Object(out))
}

fn skipped_report(procedure: &Procedure, why: String) -> Report {
    Report {
        procedure: procedure.name.clone(),
        verdict: Verdict::Skip,
        steps: vec![StepReport::skipped(0, None, &why)],
        duration: Duration::ZERO,
        params: Value::Object(Default::default()),
    }
}

/// Run every procedure of a section sequentially; never aborts on failure.
pub async fn run_section(
    registry: &Registry,
    deck: &Deck,
    section: &str,
    opts: SectionOptions,
) -> SectionReport {
    let started = Instant::now();
    let procedures: Vec<Procedure> = deck
        .sections
        .iter()
        .filter(|ls| ls.section.section == section)
        .flat_map(|ls| ls.section.procedures.clone())
        .collect();

    let send = |ev: SectionEvent| {
        if let Some(tx) = &opts.events {
            let _ = tx.send(ev);
        }
    };

    let mut reports = Vec::with_capacity(procedures.len());
    let mut verdict = Verdict::Skip;
    for (index, procedure) in procedures.iter().enumerate() {
        send(SectionEvent::ProcedureStarted {
            index,
            name: procedure.name.clone(),
        });
        let report = if opts.cancel.is_cancelled() {
            skipped_report(procedure, "run cancelled".into())
        } else if procedure.destructive && !opts.include_destructive {
            skipped_report(procedure, "destructive; run it explicitly".into())
        } else {
            match params_from_defaults(procedure) {
                Err(why) => skipped_report(procedure, why),
                Ok(params) => {
                    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
                    let forward = opts.events.clone();
                    let pump = tokio::spawn(async move {
                        while let Some(ev) = rx.recv().await {
                            if let Some(tx) = &forward {
                                let _ = tx.send(SectionEvent::Run(ev));
                            }
                        }
                    });
                    let report = run_procedure(
                        registry,
                        deck,
                        procedure,
                        RunOptions {
                            profile: opts.profile.clone(),
                            params,
                            events: Some(tx),
                            cancel: opts.cancel.clone(),
                            redact: opts.redact.clone(),
                        },
                    )
                    .await;
                    let _ = pump.await;
                    report
                }
            }
        };
        verdict = verdict.combine(report.verdict);
        send(SectionEvent::ProcedureFinished {
            index,
            verdict: report.verdict,
            reason: report.reason().map(String::from),
        });
        reports.push(report);
    }

    SectionReport {
        section: section.to_string(),
        verdict,
        reports,
        duration: started.elapsed(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connector::{CallCtx, Connector, ConnectorError};
    use serde_json::json;

    struct OkExec;

    #[async_trait::async_trait]
    impl Connector for OkExec {
        fn kind(&self) -> &'static str {
            "exec"
        }
        async fn execute(&self, _p: Value, _c: &CallCtx) -> Result<Value, ConnectorError> {
            Ok(json!({"success": true}))
        }
    }

    #[tokio::test]
    async fn section_goes_on_after_a_procedure_that_misses_something() {
        let steps = json!([{"exec": {"cmd": ["true"]}}]);
        let section = json!({"section": "S", "procedures": [
            {"name": "a", "requires": {"commands": ["/nonexistent/tool"]}, "steps": steps},
            {"name": "b", "steps": steps},
        ]});
        let deck = Deck {
            root: "/dev/null".into(),
            meta: serde_json::from_value(json!({"name": "t"})).unwrap(),
            sections: vec![consolier_spec::LoadedSection {
                file: "s.yaml".into(),
                section: serde_json::from_value(section).unwrap(),
            }],
        };
        let mut registry = Registry::default();
        registry.register(std::sync::Arc::new(OkExec));
        let opts = SectionOptions {
            profile: json!({}),
            include_destructive: false,
            events: None,
            cancel: CancellationToken::new(),
            redact: Redactor::default(),
        };
        let report = run_section(&registry, &deck, "S", opts).await;
        let verdicts: Vec<_> = report.reports.iter().map(|r| r.verdict).collect();
        assert_eq!(verdicts, [Verdict::Skip, Verdict::Ok]);
        assert_eq!(report.verdict, Verdict::Ok);
    }
}
