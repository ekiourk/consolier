//! `${env:VAR}` / `${file:/path}` / `${cmd:command}` references in connection
//! and profile strings. Resolved once at deck load; every resolved value is
//! redacted from output, results, and reports.

use serde_json::Value;

/// Resolve every ref in-place; returns the resolved values (for redaction).
pub fn resolve_refs(value: &mut Value) -> Result<Vec<String>, String> {
    let re = regex_lite::Regex::new(r"\$\{(env|file|cmd):([^}]*)\}").expect("static regex");
    let mut secrets = Vec::new();
    walk(value, &re, &mut secrets)?;
    Ok(secrets)
}

fn walk(
    value: &mut Value,
    re: &regex_lite::Regex,
    secrets: &mut Vec<String>,
) -> Result<(), String> {
    match value {
        Value::String(s) => {
            if !s.contains("${") {
                return Ok(());
            }
            let mut out = String::new();
            let mut last = 0;
            for cap in re.captures_iter(&s.clone()) {
                let whole = cap.get(0).expect("match");
                let kind = &cap[1];
                let arg = cap[2].trim();
                let resolved = resolve_one(kind, arg)?;
                out.push_str(&s[last..whole.start()]);
                out.push_str(&resolved);
                secrets.push(resolved);
                last = whole.end();
            }
            out.push_str(&s[last..]);
            *s = out;
            Ok(())
        }
        Value::Array(items) => items.iter_mut().try_for_each(|i| walk(i, re, secrets)),
        Value::Object(map) => map.values_mut().try_for_each(|v| walk(v, re, secrets)),
        _ => Ok(()),
    }
}

fn resolve_one(kind: &str, arg: &str) -> Result<String, String> {
    match kind {
        "env" => std::env::var(arg).map_err(|_| format!("${{env:{arg}}}: variable not set")),
        "file" => std::fs::read_to_string(arg)
            .map(|s| s.trim_end().to_string())
            .map_err(|e| format!("${{file:{arg}}}: {e}")),
        "cmd" => {
            let out = std::process::Command::new("sh")
                .args(["-c", arg])
                .output()
                .map_err(|e| format!("${{cmd:{arg}}}: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "${{cmd:{arg}}}: exited with {:?}",
                    out.status.code()
                ));
            }
            Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
        }
        _ => unreachable!("regex restricts kinds"),
    }
}

/// Push `s` and its JSON-escaped form (the shape a secret takes inside
/// JSON text — jq errors, plugin request logs) if they differ.
fn push_with_escaped(v: &mut Vec<String>, s: &str) {
    v.push(s.to_string());
    let encoded = serde_json::to_string(s).unwrap_or_else(|_| s.to_string());
    if encoded.len() >= 2 {
        let escaped = &encoded[1..encoded.len() - 1];
        if escaped.len() >= 4 && escaped != s {
            v.push(escaped.to_string());
        }
    }
}

/// Replaces every known secret with `•••` in strings, values, and lines.
#[derive(Clone, Default)]
pub struct Redactor(Vec<String>);

impl Redactor {
    /// Values shorter than 4 chars are skipped — redacting "1" would shred output.
    /// Each line of a multi-line secret is registered too: streamed output
    /// is redacted per line, so a whole-secret match would never fire for
    /// e.g. a PEM key. Lines under 4 chars stay unredacted (same policy).
    pub fn new(secrets: impl IntoIterator<Item = String>) -> Self {
        let mut v: Vec<String> = Vec::new();
        for secret in secrets {
            if secret.len() < 4 {
                continue;
            }
            for line in secret.lines() {
                let line = line.trim_end_matches('\r');
                if line.len() >= 4 {
                    push_with_escaped(&mut v, line);
                }
            }
            push_with_escaped(&mut v, &secret);
        }
        v.sort();
        v.dedup();
        // Longest first so substrings of other secrets don't leave fragments.
        v.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Redactor(v)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// A redactor covering both this one's secrets and `other`'s.
    pub fn merged(&self, other: &Redactor) -> Redactor {
        let mut all = self.0.clone();
        all.extend(other.0.iter().cloned());
        Redactor::new(all)
    }

    /// This redactor plus the values of the procedure's `secret`-typed
    /// params in `params` — the per-run augmentation the runner applies
    /// so call contexts (and anything built from them) redact uniformly.
    pub fn with_secret_params(
        self,
        procedure: &consolier_spec::Procedure,
        params: &Value,
    ) -> Redactor {
        let extra: Vec<String> = procedure
            .params
            .iter()
            .filter(|p| p.kind == consolier_spec::ParamType::Secret)
            .filter_map(|p| match params.get(&p.name) {
                Some(Value::String(s)) => Some(s.clone()),
                // A numeric/bool secret default arrives as a JSON scalar;
                // register its textual form so occurrences are masked.
                Some(Value::Number(n)) => Some(n.to_string()),
                Some(Value::Bool(b)) => Some(b.to_string()),
                _ => None,
            })
            .collect();
        let mut all = self.0;
        all.extend(extra);
        Redactor::new(all)
    }

    pub fn into_inner(self) -> Vec<String> {
        self.0
    }

    pub fn redact_str(&self, s: &str) -> String {
        let mut out = s.to_string();
        for secret in &self.0 {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), "•••");
            }
        }
        out
    }

    pub fn redact_value(&self, value: &mut Value) {
        if self.is_empty() {
            return;
        }
        match value {
            Value::String(s) => *s = self.redact_str(s),
            // An all-digit secret comes back from JSON parsing as a number
            // (exec stdout, a numeric-looking param). Mask it only on an
            // exact textual match — substring matching would mask
            // ordinary numbers that merely contain the digits.
            Value::Number(n) => {
                if self.0.iter().any(|s| s == &n.to_string()) {
                    *value = Value::String("•••".to_string());
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|i| self.redact_value(i)),
            // Keys stay intact: masking them breaks key lookups (table
            // columns), renames report fields, and can collapse distinct
            // keys. UIs mask key *text* at draw time instead.
            Value::Object(map) => map.values_mut().for_each(|v| self.redact_value(v)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_file_ref_and_collects_secret() {
        let path = std::env::temp_dir().join(format!("consolier-secret-{}", std::process::id()));
        std::fs::write(&path, "hunter2xx\n").unwrap();
        let url = format!("postgres://u:${{file:{}}}@h/db", path.display());
        let mut v = serde_json::json!({"conn": {"url": url}});
        let secrets = resolve_refs(&mut v).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(v["conn"]["url"], "postgres://u:hunter2xx@h/db");
        assert_eq!(secrets, vec!["hunter2xx"]);
        let red = Redactor::new(secrets);
        assert_eq!(red.redact_str("pw is hunter2xx!"), "pw is •••!");
    }

    #[test]
    fn redactor_replaces_each_line_of_a_multiline_secret() {
        // Streamed output is redacted line by line; a secret that spans
        // lines (e.g. a PEM key from `${file:}`) must still match per line.
        let red = Redactor::new(vec!["ALPHASECRETLINE\nBETASECRETLINE".to_string()]);
        assert_eq!(red.redact_str("got BETASECRETLINE ok"), "got ••• ok");
        assert_eq!(red.redact_str("ALPHASECRETLINE"), "•••");
    }

    #[test]
    fn redactor_replaces_a_whole_multiline_secret_in_one_string() {
        let red = Redactor::new(vec!["ALPHASECRETLINE\nBETASECRETLINE".to_string()]);
        assert_eq!(
            red.redact_str("x ALPHASECRETLINE\nBETASECRETLINE y"),
            "x ••• y"
        );
    }

    #[test]
    fn redactor_replaces_json_escaped_secret_forms() {
        // Secrets containing quotes/backslashes/newlines appear escaped
        // inside JSON text (jq errors, plugin request logs) — the raw
        // form no longer matches there.
        let red = Redactor::new(vec!["quo\"te-secret99".to_string()]);
        assert_eq!(
            red.redact_str(r#"{"token":"quo\"te-secret99"}"#),
            r#"{"token":"•••"}"#
        );
    }

    #[test]
    fn with_secret_params_registers_numeric_secret_values() {
        let procedure: consolier_spec::Procedure = serde_json::from_value(serde_json::json!({
            "name": "p",
            "steps": [{"exec": {"cmd": ["true"]}}],
            "params": [{"name": "code", "type": "secret", "default": 987654321}]
        }))
        .unwrap();
        let red = Redactor::default()
            .with_secret_params(&procedure, &serde_json::json!({"code": 987654321}));
        assert_eq!(red.redact_str("code is 987654321"), "code is •••");
    }

    #[test]
    fn redactor_replaces_a_number_that_exactly_matches_a_secret() {
        // An all-digit secret (quoted default, or --param) comes back from
        // exec stdout parsing as a JSON number, not a string.
        let red = Redactor::new(vec!["987654321".to_string()]);
        let mut v =
            serde_json::json!({"code": 987654321, "other": 12345, "nested": [{"code": 987654321}]});
        red.redact_value(&mut v);
        assert_eq!(v["code"], "•••");
        assert_eq!(v["other"], 12345);
        assert_eq!(v["nested"][0]["code"], "•••");
    }

    #[test]
    fn redactor_leaves_numbers_that_only_contain_a_secret_as_substring() {
        let red = Redactor::new(vec!["987654321".to_string()]);
        let mut v = serde_json::json!({"code": 1987654321});
        red.redact_value(&mut v);
        assert_eq!(v["code"], 1987654321);
    }

    #[test]
    fn redactor_leaves_object_keys_aligned_with_their_values() {
        // Keys are NOT masked: renaming a key breaks table lookups by
        // column name, renames report fields ("success": true), and can
        // collapse distinct keys into one. Values still mask.
        let red = Redactor::new(vec!["production".to_string()]);
        let mut v = serde_json::json!({
            "aaa": "A-VAL", "production": "P-VAL", "zzz": "Z-VAL", "stage": "production"
        });
        red.redact_value(&mut v);
        assert_eq!(v["aaa"], "A-VAL");
        assert_eq!(v["production"], "P-VAL");
        assert_eq!(v["zzz"], "Z-VAL");
        assert_eq!(v["stage"], "•••");
        assert_eq!(
            v.as_object().unwrap().len(),
            4,
            "no entries may collapse: {v}"
        );
    }

    #[test]
    fn missing_env_is_an_error() {
        let mut v = serde_json::json!("${env:CONSOLIER_TEST_MISSING_VAR}");
        assert!(resolve_refs(&mut v).is_err());
    }

    #[test]
    fn cmd_ref_resolves() {
        let mut v = serde_json::json!("${cmd:echo -n abc-def}");
        let secrets = resolve_refs(&mut v).unwrap();
        assert_eq!(v, "abc-def");
        assert_eq!(secrets, vec!["abc-def"]);
    }
}
