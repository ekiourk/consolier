//! The deck of `deck new --template cloudflare`, with a made-up `cf` command.
//! No test runs the real one.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use consolier_spec::Widget;
use serde_json::{Value, json};

fn deck_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../decks/cloudflare")
}

/// Answers like cf 1.4.0: notes and errors go to stderr, numbers are text.
/// Writes down what it was asked, one argument per line and one file per call,
/// as a view makes several calls at once.
const CF: &str = r#"#!/bin/sh
printf '%s\n' "$@" "account=$CLOUDFLARE_ACCOUNT_ID" >"$HOME/asked/$$"
fail() { printf '\n{"error":{"kind":"api","message":"%s"}}\n' "$1" >&2; exit 1; }
[ ! -e "$HOME/fails" ] || { read -r why <"$HOME/fails"; fail "$why"; }
rows() { if [ -e "$HOME/quiet" ]; then echo '{"data":[]}'; else echo "{\"data\":[$1]}"; fi; }
case "$1 $2 $*" in
"zones get "*)
    echo '{"id":"z1","name":"shop.example","status":"active","paused":false,
        "development_mode":0,"plan":{"name":"Free Website"}}' ;;
"dns records "*)
    echo 'result_info: {"count":1}' >&2
    echo '[{"type":"A","name":"shop.example","content":"192.0.2.1","proxied":true,"ttl":1}]' ;;
"sql query "*"GROUP BY hour"*)
    rows '{"hour":"2026-12-31 09:00:00","requests":"200","errors":"3","without_origin":"150","bytes":"5000"}' ;;
"sql query "*"GROUP BY path"*)
    rows '{"path":"/cart","status":"502","requests":"3"}' ;;
"sql query "*)
    if [ -e "$HOME/quiet" ]; then echo '{"data":[{"requests":"0","errors":"0"}]}'
    else echo '{"data":[{"requests":"200","errors":"3"}]}'; fi ;;
"cache purge "*) echo '{"id":"z1"}' ;;
*) fail "not expected: $*" ;;
esac
"#;

/// A copy of the deck, made like a user makes it, with the made-up `cf`.
struct Copy(PathBuf);

impl Copy {
    fn new(name: &str) -> Copy {
        let id = std::process::id();
        let home = std::env::temp_dir().join(format!("consolier-cf-deck-test-{id}-{name}"));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::create_dir_all(home.join("asked")).unwrap();
        let copy = Copy(home);
        let cf = copy.0.join("bin/cf");
        std::fs::write(&cf, CF).unwrap();
        std::fs::set_permissions(&cf, PermissionsExt::from_mode(0o755)).unwrap();
        let made = copy.consolier(&["deck", "new", "mine", "--template", "cloudflare"]);
        assert!(made.status.success(), "{made:?}");
        let file = copy.0.join("mine/deck.yaml");
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text.matches("my-zone-id").count(), 1);
        std::fs::write(file, text.replace("my-zone-id", "z1")).unwrap();
        copy
    }

    fn with(self, file: &str, text: &str) -> Copy {
        std::fs::write(self.0.join(file), text).unwrap();
        self
    }

    fn consolier(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let bin = self.0.join("bin");
        let mut command = Command::new(env!("CARGO_BIN_EXE_consolier"));
        command
            .args(args)
            .current_dir(&self.0)
            .env("HOME", &self.0)
            // Only the made-up one is there, so no test can reach a real `cf`.
            .env("PATH", bin)
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env_remove("CONSOLIER_DECK")
            .env_remove("CLOUDFLARE_ACCOUNT_ID")
            .stdin(Stdio::null());
        command
    }

    fn view(&self, name: &str) -> Value {
        let out = self.consolier(&["view", name, "--deck", "mine"]);
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"))
    }

    /// The arguments of each call of `cf`.
    fn asked(&self) -> Vec<Vec<String>> {
        let files = std::fs::read_dir(self.0.join("asked")).unwrap();
        let calls = files.map(|file| std::fs::read_to_string(file.unwrap().path()).unwrap());
        calls
            .map(|call| call.lines().map(String::from).collect())
            .collect()
    }

    /// The account of each question about the traffic.
    fn accounts(&self) -> Vec<String> {
        let mut asked = self.asked();
        asked.retain(|call| call[0] == "sql");
        asked
            .into_iter()
            .filter_map(|mut call| call.pop())
            .collect()
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the badge with this label is good for these sources.
fn badge(label: &str, sources: &Value) -> bool {
    let deck = consolier::validate_deck(&deck_dir(), None).unwrap().deck;
    let view = consolier::find_view(&deck, "Website").expect("the view");
    let mut nodes = vec![&view.layout];
    while let Some(node) = nodes.pop() {
        nodes.extend(&node.children);
        if let Some(Widget::Status {
            assert,
            label: Some(found),
            ..
        }) = &node.widget
            && found == label
        {
            return consolier_expr::jq_eval(assert, sources).is_ok_and(|out| out == [json!(true)]);
        }
    }
    panic!("no badge named {label:?}");
}

const ACTIVE: &str = "domain is active";
const FEW_ERRORS: &str = "under 1% errors in the last hour";

#[test]
fn deck_has_no_errors_or_warnings() {
    let outcome = consolier::validate_deck(&deck_dir(), None).expect("deck loads");
    let found: Vec<String> = outcome.diagnostics.iter().map(|d| d.to_string()).collect();
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn built_in_files_are_the_ones_in_the_repository() {
    let entries = std::fs::read_dir(deck_dir()).unwrap();
    let mut files: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    let built_in = consolier::templates::CLOUDFLARE.iter();
    let mut built_in: Vec<&str> = built_in.map(|(name, _)| *name).collect();
    built_in.sort();
    assert_eq!(built_in, files);
}

#[test]
fn view_shows_the_website() {
    let shown = Copy::new("shows").view("Website");
    let expected = json!({
        "zone": {"name": "shop.example", "status": "active", "paused": false,
                 "dev_mode": false, "plan": "Free Website"},
        "last_hour": {"requests": 200, "errors": 3},
        "traffic": [{"hour": "2026-12-31T09:00:00Z", "requests": 200, "errors": 3,
                     "without_origin": 150, "size": 5000}],
        "failed": [{"status": 502, "path": "/cart", "requests": 3}],
    });
    assert_eq!(shown, expected);
}

#[test]
fn dns_view_shows_every_record_in_a_table_that_scrolls() {
    let copy = Copy::new("dns");
    let record =
        json!({"type": "A", "name": "shop.example", "content": "192.0.2.1", "proxied": true});
    assert_eq!(copy.view("DNS"), json!({"dns": [record]}));
    // cf stops at 100 records without it.
    let asked = copy.asked().remove(0).join(" ");
    assert!(asked.contains("--per-page 50000"), "{asked}");
    // Only the first table of a view scrolls.
    let deck = consolier::validate_deck(&deck_dir(), None).unwrap().deck;
    let view = consolier::find_view(&deck, "DNS").expect("the view");
    assert!(matches!(&view.layout.widget, Some(Widget::Table { from, .. }) if from == "dns"));
}

#[test]
fn server_errors_are_the_first_of_the_failed_pages() {
    let copy = Copy::new("order");
    copy.view("Website");
    let asked = copy.asked().into_iter().map(|call| call.join(" "));
    let failed: Vec<String> = asked
        .filter(|call| call.contains("GROUP BY path"))
        .collect();
    assert_eq!(failed.len(), 1);
    let order = "ORDER BY server_errors DESC, requests DESC";
    assert!(failed[0].contains(order), "{failed:?}");
}

#[test]
fn account_of_the_deck_or_else_of_the_shell_is_used() {
    // cf takes an empty one for none, and finds the account itself.
    let copy = Copy::new("no-account");
    copy.view("Website");
    assert_eq!(copy.accounts(), ["account="; 3]);

    let copy = Copy::new("account-of-the-shell");
    let mut command = copy.command(&["view", "Website", "--deck", "mine"]);
    command.env("CLOUDFLARE_ACCOUNT_ID", "a2").output().unwrap();
    assert_eq!(copy.accounts(), ["account=a2"; 3]);

    let copy = Copy::new("account");
    let file = copy.0.join("mine/deck.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    let empty = r#"account: """#;
    assert_eq!(text.matches(empty).count(), 1);
    std::fs::write(file, text.replace(empty, "account: a1")).unwrap();
    copy.view("Website");
    assert_eq!(copy.accounts(), ["account=a1"; 3]);
}

#[test]
fn every_question_is_about_the_zone_of_the_deck() {
    let copy = Copy::new("zone");
    copy.view("Website");
    copy.view("DNS");
    let asked = copy.asked();
    assert_eq!(asked.len(), 5, "{asked:?}");
    for call in asked {
        // `cf sql` ignores `--zone` and would answer for the whole account.
        let option = if call[0] == "sql" {
            "--scope-zone"
        } else {
            "--zone"
        };
        let at = call.iter().position(|arg| arg == option);
        let at = at.unwrap_or_else(|| panic!("{call:?}"));
        assert_eq!(call[at + 1], "z1", "{call:?}");
    }
}

#[test]
fn website_without_visitors_is_healthy() {
    let shown = Copy::new("quiet").with("quiet", "").view("Website");
    assert_eq!(shown["last_hour"], json!({"requests": 0, "errors": 0}));
    assert_eq!(shown["traffic"], json!([]));
    assert_eq!(shown["failed"], json!([]));
    assert!(badge(ACTIVE, &shown) && badge(FEW_ERRORS, &shown));
}

#[test]
fn errors_count_from_one_in_a_hundred() {
    let with = |errors: u32| json!({"last_hour": {"requests": 200, "errors": errors}});
    assert!(badge(FEW_ERRORS, &with(1)));
    assert!(!badge(FEW_ERRORS, &with(2)));
}

#[test]
fn domain_that_is_paused_or_not_set_up_is_not_active() {
    let zone = |status: &str, paused: bool| json!({"zone": {"status": status, "paused": paused}});
    assert!(badge(ACTIVE, &zone("active", false)));
    assert!(!badge(ACTIVE, &zone("active", true)));
    assert!(!badge(ACTIVE, &zone("pending", false)));
}

#[test]
fn refusal_is_shown_with_its_reason_and_is_not_healthy() {
    let shown = Copy::new("refused")
        .with("fails", "Zone not found: z1\n")
        .view("Website");
    let sources = shown.as_object().unwrap();
    assert_eq!(sources.len(), 4);
    for (name, source) in sources {
        let error = source["error"].as_str().unwrap_or_default();
        assert!(error.contains("Zone not found: z1"), "{name}: {source}");
    }
    assert!(!badge(ACTIVE, &shown) && !badge(FEW_ERRORS, &shown));
}

#[test]
fn deck_does_not_open_without_cf() {
    let copy = Copy::new("missing");
    std::fs::remove_file(copy.0.join("bin/cf")).unwrap();
    let out = copy.consolier(&["view", "Website", "--deck", "mine"]);
    assert_eq!(out.status.code(), Some(64), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains(r#"needs the command "cf""#), "{said}");
}

#[test]
fn clearing_the_cache_asks_for_all_of_this_zone() {
    let copy = Copy::new("clear");
    let out = copy.consolier(&["run", "clear-cache", "--deck", "mine"]);
    assert!(out.status.success(), "{out:?}");
    let body = r#"{"purge_everything": true}"#;
    let expected = ["cache", "purge", "--zone", "z1", "--body", body, "--force"];
    let asked = copy.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0][..7], expected);
}

#[test]
fn cache_that_was_not_cleared_is_a_failure() {
    let copy = Copy::new("not-cleared").with("fails", "Authentication error\n");
    let out = copy.consolier(&["run", "clear-cache", "--deck", "mine"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("Authentication error"), "{said}");
}

#[test]
fn clearing_the_cache_is_marked_as_destructive() {
    let deck = consolier::validate_deck(&deck_dir(), None).unwrap().deck;
    let clear = consolier::find_procedure(&deck, "clear-cache").expect("the procedure");
    assert!(clear.destructive);
}
