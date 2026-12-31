use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::duration::{HumanDuration, Refresh};

fn default_includes() -> Vec<String> {
    vec!["*.yaml".into(), "*.yml".into()]
}
fn default_true() -> bool {
    true
}
fn default_get() -> String {
    "GET".into()
}

// ---------------------------------------------------------------- deck.yaml

/// The root file of a deck (`deck.yaml`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeckFile {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    /// Spec revision this deck is written against. 0 while the spec is pre-1.0.
    #[serde(default)]
    pub spec_version: u32,
    #[serde(default)]
    pub doc: Option<String>,
    /// Globs (relative to the deck directory) for section files. `deck.yaml` is always skipped.
    #[serde(default = "default_includes")]
    pub includes: Vec<String>,
    /// Named environment overlays. `defaults` is the base; `--profile X` deep-merges X over it.
    #[serde(default)]
    pub profiles: IndexMap<String, Value>,
    /// Named, typed endpoints that calls reference via `conn`.
    #[serde(default)]
    pub connections: IndexMap<String, Connection>,
    #[serde(default)]
    pub requires: Option<Requires>,
    #[serde(default)]
    pub theme: Option<Theme>,
    /// No effect yet. Global keybinding overrides: action name -> key.
    #[serde(default)]
    pub keymap: IndexMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Requires {
    #[serde(default)]
    pub plugins: Vec<String>,
    #[serde(default)]
    pub env: Vec<String>,
    #[serde(default)]
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Connection {
    Kubernetes {
        #[serde(default)]
        context: Option<String>,
        #[serde(default)]
        namespace: Option<String>,
        #[serde(default)]
        kubeconfig: Option<String>,
    },
    Postgres {
        url: String,
    },
    Sqlite {
        path: String,
    },
    Http {
        base_url: String,
        #[serde(default)]
        headers: IndexMap<String, String>,
        #[serde(default)]
        ca_bundle: Option<String>,
        #[serde(default)]
        bearer: Option<String>,
    },
    Grpc {
        endpoint: String,
        #[serde(default)]
        descriptor_set: Option<String>,
        #[serde(default)]
        tls: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    /// No effect yet. `dark` or `light`.
    #[serde(default)]
    pub base: Option<String>,
    /// Token overrides: ok/warn/fail/skip/muted/accent -> colour.
    #[serde(default)]
    pub palette: IndexMap<String, String>,
}

// ------------------------------------------------------------ section files

/// One section file: a node in the menu tree with views and procedures.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Section {
    /// Menu path; "/" nests: `Storage / Disks`.
    pub section: String,
    /// No effect yet.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub doc: Option<String>,
    #[serde(default)]
    pub views: Vec<View>,
    #[serde(default)]
    pub procedures: Vec<Procedure>,
}

// ------------------------------------------------------------------- views

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub name: String,
    #[serde(default)]
    pub doc: Option<String>,
    #[serde(default)]
    pub refresh: Refresh,
    /// Named data sources; widgets bind to them via `from`.
    pub sources: IndexMap<String, Call>,
    pub layout: LayoutNode,
    #[serde(default)]
    pub actions: Vec<Action>,
}

/// A key binding on a view that runs a procedure, with the selected row available
/// as `row` in templated params.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub key: String,
    /// Procedure name.
    pub run: String,
    #[serde(default)]
    pub params: IndexMap<String, Value>,
    /// Ask before running, even if the procedure is not destructive.
    #[serde(default)]
    pub confirm: Option<bool>,
    #[serde(default)]
    pub doc: Option<String>,
}

/// A node in the recursive split tree: either a widget (leaf) or children.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutNode {
    #[serde(default)]
    pub direction: Option<Direction>,
    /// `"60%"` or a fixed cell count like `"10"`; unsized nodes share what remains.
    #[serde(default)]
    pub size: Option<String>,
    #[serde(default)]
    pub children: Vec<LayoutNode>,
    #[serde(default)]
    pub widget: Option<Widget>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Horizontal,
    Vertical,
}

/// A table column: the name of a field, or that and how to show its values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub show: Option<Show>,
}

/// How a table shows the values of a column. One that does not fit, such as
/// text where a size is expected, is shown unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    /// A time, as how long ago it was: `3d`. Takes RFC 3339 text, or seconds
    /// since 1970.
    Age,
    /// A number of bytes: `1.4 GB`.
    Size,
    /// A word such as `Running` or `failed`, in the color of what it means.
    Status,
}

/// How a column is written in a deck.
#[derive(Serialize, JsonSchema)]
#[serde(untagged)]
enum ColumnForm {
    Name(String),
    Shown(ShownColumn),
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ShownColumn {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    show: Option<Show>,
}

impl Serialize for Column {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let name = self.name.clone();
        let form = match self.show {
            None => ColumnForm::Name(name),
            show => ColumnForm::Shown(ShownColumn { name, show }),
        };
        form.serialize(s)
    }
}

// By hand and not "untagged", whose errors do not say what is wrong.
impl<'de> Deserialize<'de> for Column {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(name) => Ok(Column { name, show: None }),
            other => {
                let shown = ShownColumn::deserialize(other).map_err(serde::de::Error::custom)?;
                Ok(Column {
                    name: shown.name,
                    show: shown.show,
                })
            }
        }
    }
}

impl JsonSchema for Column {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Column".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        ColumnForm::json_schema(generator)
    }
}

/// `from` fields are `source-name [| jq]`; the jq part sees `$selected`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Widget {
    Table {
        from: String,
        #[serde(default)]
        columns: Vec<Column>,
        #[serde(default)]
        filter: bool,
        #[serde(default)]
        sort: Option<String>,
        #[serde(default)]
        highlight: Option<Highlight>,
    },
    Keyvalue {
        from: String,
    },
    Log {
        from: String,
        /// No effect yet.
        #[serde(default)]
        follow: bool,
    },
    Text {
        #[serde(default)]
        from: Option<String>,
        #[serde(default)]
        content: Option<String>,
    },
    Markdown {
        #[serde(default)]
        from: Option<String>,
        #[serde(default)]
        content: Option<String>,
    },
    Gauge {
        from: String,
        #[serde(default)]
        max: Option<f64>,
        #[serde(default)]
        label: Option<String>,
    },
    Sparkline {
        from: String,
        #[serde(default)]
        history: Option<u32>,
    },
    Chart {
        from: String,
        #[serde(default)]
        history: Option<u32>,
    },
    Tree {
        from: String,
    },
    Status {
        /// jq over the sources object; truthy renders OK, else FAIL (WARN if warn_only).
        assert: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        warn_only: bool,
    },
    Tabs {
        tabs: Vec<Tab>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tab {
    pub name: String,
    pub layout: LayoutNode,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Highlight {
    /// jq over the row; truthy rows get `style`.
    pub when: String,
    /// A theme token: ok/warn/fail/muted/accent.
    pub style: String,
}

// -------------------------------------------------------------- procedures

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Procedure {
    pub name: String,
    #[serde(default)]
    pub doc: Option<String>,
    /// Destructive procedures get a confirm dialog and a warning glyph.
    #[serde(default)]
    pub destructive: bool,
    /// Leave this procedure out of the TUI menu, for checks meant for CI or
    /// cron. The palette still lists it, and every kind of run includes it.
    #[serde(default)]
    pub headless_only: bool,
    /// Downgrades FAIL/ERROR to WARN (environment gap, not defect).
    #[serde(default)]
    pub warn_only: bool,
    /// Limit for all steps together.
    #[serde(default)]
    pub timeout: Option<HumanDuration>,
    #[serde(default)]
    pub requires: Option<ProcRequires>,
    #[serde(default)]
    pub params: Vec<Param>,
    pub steps: Vec<Step>,
    /// What to render when the run finishes; `from` is `step-id [| jq]`.
    #[serde(default)]
    pub output: Vec<OutputSpec>,
}

/// Missing requirements turn the procedure into SKIP with a reason.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProcRequires {
    #[serde(default)]
    pub connections: Vec<String>,
    #[serde(default)]
    pub plugins: Vec<String>,
    #[serde(default)]
    pub env: Vec<String>,
    #[serde(default)]
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Param {
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: ParamType,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<Value>,
    /// Regex the (string) value must match.
    #[serde(default)]
    pub pattern: Option<String>,
    #[serde(default)]
    pub doc: Option<String>,
    #[serde(default)]
    pub choices: Vec<String>,
    /// Fetch choices live instead of listing them.
    #[serde(default)]
    pub choices_from: Option<Call>,
}

impl Param {
    /// Enforce `pattern` on a candidate string value.
    pub fn check_pattern(&self, value: &str) -> Result<(), String> {
        let Some(pattern) = &self.pattern else {
            return Ok(());
        };
        let re = regex_lite::Regex::new(pattern)
            .map_err(|e| format!("param {:?}: invalid pattern: {e}", self.name))?;
        if re.is_match(value) {
            Ok(())
        } else if self.kind == ParamType::Secret {
            // Never echo a rejected secret value into errors/reports.
            Err(format!("param {:?} does not match {pattern:?}", self.name))
        } else {
            Err(format!(
                "param {:?}: {value:?} does not match {pattern:?}",
                self.name
            ))
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    #[default]
    String,
    Int,
    Float,
    Bool,
    Duration,
    Choice,
    Multichoice,
    Secret,
    Path,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutputSpec {
    /// Widget kind: table, keyvalue, log, text, markdown, tree or gauge.
    pub widget: String,
    /// `step-id [| jq]`.
    pub from: String,
}

/// One step: at most one connector call, plus modifiers. A step with `assert`
/// and no call is a pure assertion over `{params, steps, ...}`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Step {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub doc: Option<String>,

    #[serde(default)]
    pub exec: Option<ExecCall>,
    #[serde(default)]
    pub net: Option<NetCall>,
    #[serde(default)]
    pub http: Option<HttpCall>,
    #[serde(default)]
    pub kubernetes: Option<KubernetesCall>,
    #[serde(default)]
    pub sql: Option<SqlCall>,
    #[serde(default)]
    pub grpc: Option<GrpcCall>,
    #[serde(default)]
    pub plugin: Option<PluginCall>,

    /// jq applied to the call result.
    #[serde(default)]
    pub transform: Option<String>,
    /// jq over `{params, steps, ...}`; falsy skips the step.
    #[serde(default)]
    pub when: Option<String>,
    /// jq over `{params, steps, ...}` producing a stream; the step runs once per
    /// item (`item` in templates), results collected into an array.
    #[serde(default)]
    pub for_each: Option<String>,
    #[serde(default)]
    pub retry: Option<Retry>,
    /// jq over the call result; retry until truthy (requires `retry`).
    #[serde(default)]
    pub until: Option<String>,
    /// jq over `{params, steps, ...}`; falsy fails the step.
    #[serde(default)]
    pub assert: Option<String>,
    /// Template shown when the assert fails.
    #[serde(default)]
    pub fail: Option<String>,
    #[serde(default)]
    pub warn_only: bool,
    /// Limit for the whole step: all attempts, the waits between them, and
    /// all `for_each` items together.
    #[serde(default)]
    pub timeout: Option<HumanDuration>,
    /// No effect yet: the call's raw output is always streamed to the run pane.
    #[serde(default = "default_true")]
    pub capture: bool,
    /// No effect yet: `for_each` runs one item after another.
    #[serde(default)]
    pub parallel: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Retry {
    pub attempts: u32,
    pub every: HumanDuration,
}

/// A bare connector call (view sources, `choices_from`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Call {
    /// jq applied to the (successful) result.
    #[serde(default)]
    pub transform: Option<String>,
    /// Limit for the call; 30s when neither this nor the `net` or `http`
    /// call sets one.
    #[serde(default)]
    pub timeout: Option<HumanDuration>,
    #[serde(default)]
    pub exec: Option<ExecCall>,
    #[serde(default)]
    pub net: Option<NetCall>,
    #[serde(default)]
    pub http: Option<HttpCall>,
    #[serde(default)]
    pub kubernetes: Option<KubernetesCall>,
    #[serde(default)]
    pub sql: Option<SqlCall>,
    #[serde(default)]
    pub grpc: Option<GrpcCall>,
    #[serde(default)]
    pub plugin: Option<PluginCall>,
}

macro_rules! call_accessors {
    ($ty:ty) => {
        impl $ty {
            /// Names of the connector calls present (a valid item has exactly one).
            pub fn call_kinds(&self) -> Vec<&'static str> {
                let mut v = Vec::new();
                if self.exec.is_some() {
                    v.push("exec");
                }
                if self.net.is_some() {
                    v.push("net");
                }
                if self.http.is_some() {
                    v.push("http");
                }
                if self.kubernetes.is_some() {
                    v.push("kubernetes");
                }
                if self.sql.is_some() {
                    v.push("sql");
                }
                if self.grpc.is_some() {
                    v.push("grpc");
                }
                if self.plugin.is_some() {
                    v.push("plugin");
                }
                v
            }

            /// The `conn` reference of this call, if its connector uses one.
            pub fn conn_ref(&self) -> Option<&str> {
                if let Some(c) = &self.http {
                    return c.conn.as_deref();
                }
                if let Some(c) = &self.kubernetes {
                    return c.conn.as_deref();
                }
                if let Some(c) = &self.sql {
                    return Some(&c.conn);
                }
                if let Some(c) = &self.grpc {
                    return Some(&c.conn);
                }
                None
            }
        }
    };
}
call_accessors!(Call);
call_accessors!(Step);

// ------------------------------------------------------------ call payloads

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExecCall {
    /// argv; no shell unless you invoke one.
    pub cmd: Vec<String>,
    #[serde(default)]
    pub env: IndexMap<String, String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub stdin: Option<String>,
    #[serde(default)]
    pub sudo: bool,
    /// No effect yet.
    #[serde(default)]
    pub pty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetCall {
    pub op: NetOp,
    /// `host`, or `host:port` for tcp/tls.
    pub target: String,
    #[serde(default)]
    pub timeout: Option<HumanDuration>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NetOp {
    Tcp,
    Dns,
    Tls,
    HttpPing,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpCall {
    /// Optional `connections` entry supplying base_url/headers/auth.
    #[serde(default)]
    pub conn: Option<String>,
    #[serde(default = "default_get")]
    pub method: String,
    /// Absolute, or relative to the connection's base_url.
    pub url: String,
    #[serde(default)]
    pub headers: IndexMap<String, String>,
    #[serde(default)]
    pub body: Option<Value>,
    #[serde(default)]
    pub timeout: Option<HumanDuration>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KubernetesCall {
    #[serde(default)]
    pub conn: Option<String>,
    pub op: K8sOp,
    #[serde(default)]
    pub api_version: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub namespace: Option<String>,
    #[serde(default)]
    pub selector: Option<String>,
    #[serde(default)]
    pub container: Option<String>,
    /// For `op: exec`.
    #[serde(default)]
    pub cmd: Vec<String>,
    /// No effect yet.
    #[serde(default)]
    pub follow: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum K8sOp {
    Get,
    List,
    Logs,
    Exec,
    /// Does not work yet: it always fails.
    Watch,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SqlCall {
    pub conn: String,
    pub query: String,
    #[serde(default)]
    pub params: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrpcCall {
    pub conn: String,
    /// Fully qualified: `package.Service/Method`.
    pub method: String,
    #[serde(default)]
    pub message: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginCall {
    pub plugin: String,
    pub op: String,
    #[serde(default)]
    pub connector: Option<String>,
    #[serde(default)]
    pub request: Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn param(kind: &str) -> Param {
        serde_json::from_value(serde_json::json!({
            "name": "p", "type": kind, "pattern": "^[a-z]+$"
        }))
        .unwrap()
    }

    #[test]
    fn secret_param_pattern_error_omits_the_rejected_value() {
        let err = param("secret")
            .check_pattern("supersecretparam1!")
            .unwrap_err();
        assert_eq!(err, "param \"p\" does not match \"^[a-z]+$\"");
    }

    #[test]
    fn string_param_pattern_error_includes_the_rejected_value() {
        let err = param("string")
            .check_pattern("supersecretparam1!")
            .unwrap_err();
        assert_eq!(
            err,
            "param \"p\": \"supersecretparam1!\" does not match \"^[a-z]+$\""
        );
    }

    fn column(yaml: &str) -> Result<Column, String> {
        serde_yaml_ng::from_str(yaml).map_err(|e| e.to_string())
    }

    #[test]
    fn column_may_be_just_a_name() {
        let name = "state".to_string();
        assert_eq!(column("state"), Ok(Column { name, show: None }));
    }

    #[test]
    fn column_may_say_how_it_is_shown() {
        let name = "created".to_string();
        let show = Some(Show::Age);
        assert_eq!(
            column("{name: created, show: age}"),
            Ok(Column { name, show })
        );
    }

    #[test]
    fn unknown_way_to_show_a_column_lists_the_known_ones() {
        let error = column("{name: created, show: colour}").unwrap_err();
        assert!(error.contains("colour"), "{error}");
        assert!(error.contains("`age`, `size`, `status`"), "{error}");
    }

    #[test]
    fn unknown_field_of_a_column_is_named() {
        let error = column("{name: created, format: age}").unwrap_err();
        assert!(error.contains("format"), "{error}");
    }

    #[test]
    fn column_is_written_the_way_it_was_read() {
        for text in ["state\n", "name: created\nshow: age\n"] {
            let written = serde_yaml_ng::to_string(&column(text).unwrap());
            assert_eq!(written.unwrap(), text);
        }
    }
}
