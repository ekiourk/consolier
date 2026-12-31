use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use clap::{Parser, Subcommand};
use consolier_core::{RunEvent, RunOptions, exit_code, to_markdown};
use tokio_util::sync::CancellationToken;

/// The package version. A test build from CI adds where it came from, such as
/// `1.0.0+pr24.228e670`.
static VERSION: LazyLock<String> = LazyLock::new(|| {
    let package = env!("CARGO_PKG_VERSION");
    match option_env!("CONSOLIER_BUILD") {
        Some(build) => format!("{package}+{build}"),
        None => package.to_string(),
    }
});

#[derive(Parser)]
#[command(
    name = "consolier",
    version = VERSION.as_str(),
    about = "A declarative operations console for the terminal"
)]
struct Cli {
    /// Deck directory for the TUI (when no subcommand is given).
    #[arg(long, default_value = ".", env = "CONSOLIER_DECK")]
    deck: PathBuf,
    /// Profile for the TUI (when no subcommand is given).
    #[arg(long)]
    profile: Option<String>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Open a tour with made-up data. Changes nothing and needs no network.
    Demo,
    /// Check a deck: spec schema, references, jq and template expressions.
    Validate {
        #[arg(long, default_value = ".", env = "CONSOLIER_DECK")]
        deck: PathBuf,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Run one procedure — or a whole section — headless, streaming output.
    Run {
        /// Procedure name (deck-global). Omit when using --section.
        procedure: Option<String>,
        /// Run every procedure of this section (destructive ones are skipped
        /// unless --include-destructive).
        #[arg(long, conflicts_with = "procedure")]
        section: Option<String>,
        #[arg(long)]
        include_destructive: bool,
        #[arg(long, default_value = ".", env = "CONSOLIER_DECK")]
        deck: PathBuf,
        #[arg(long)]
        profile: Option<String>,
        /// Repeatable: --param key=value
        #[arg(long = "param", value_parser = parse_kv)]
        params: Vec<(String, String)>,
        /// Write a JSON report here ("-" for stdout).
        #[arg(long)]
        json: Option<PathBuf>,
        /// Write a Markdown report here ("-" for stdout).
        #[arg(long)]
        md: Option<PathBuf>,
        /// Write a JUnit XML report here ("-" for stdout).
        #[arg(long)]
        junit: Option<PathBuf>,
    },
    /// Fetch a view's sources once and print them as JSON.
    View {
        /// View name, optionally qualified as Section/name.
        view: String,
        #[arg(long, default_value = ".", env = "CONSOLIER_DECK")]
        deck: PathBuf,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Emit the deck/section JSON Schemas (for editor completion and CI).
    Schema {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Environment sanity: deck, connectors, kubeconfig, terminal.
    Doctor {
        #[arg(long, default_value = ".", env = "CONSOLIER_DECK")]
        deck: PathBuf,
    },
    /// Manage plugins (install/list/approve/...).
    #[command(subcommand)]
    Plugin(PluginCmd),
    /// Deck scaffolding.
    #[command(subcommand)]
    Deck(DeckCmd),
    /// Print the man page (roff) to stdout. Used by the release pipeline.
    #[command(hide = true)]
    ManPage,
}

#[derive(Subcommand)]
enum DeckCmd {
    /// Create a new deck directory.
    New {
        /// Directory to create (its basename becomes the deck name).
        name: PathBuf,
        /// `starter` (minimal), `demo` (the tour that `consolier demo` opens),
        /// `linux-host` (the full dogfood deck), `kubernetes` (one service in
        /// a cluster) or `cloudflare` (a website behind Cloudflare).
        #[arg(long, default_value = "starter")]
        template: String,
    },
}

#[derive(Subcommand)]
enum PluginCmd {
    /// Install a plugin from the registry (verified: sha256 + minisign).
    Install {
        /// `name` or `name@version`.
        name: String,
        #[command(flatten)]
        repo: RepoArgs,
    },
    /// Remove an installed plugin.
    Remove { name: String },
    /// Reinstall every installed plugin whose registry `latest` is newer.
    Update {
        #[command(flatten)]
        repo: RepoArgs,
    },
    /// Copy the whole registry into a directory (the air-gap transfer unit).
    Mirror {
        dir: PathBuf,
        #[command(flatten)]
        repo: RepoArgs,
    },
    /// Review a plugin's declared permissions and allow it to run.
    Approve {
        name: String,
        /// Skip the confirmation prompt.
        #[arg(long)]
        yes: bool,
    },
    /// Installed and approved plugins.
    List,
}

#[derive(clap::Args)]
struct RepoArgs {
    /// Registry URL or path (or $CONSOLIER_PLUGIN_REPOSITORY).
    #[arg(long)]
    repository: Option<String>,
    /// minisign public key, base64 (repeatable; or $CONSOLIER_PLUGIN_PUBKEY).
    #[arg(long = "pubkey")]
    pubkeys: Vec<String>,
    /// Skip signature verification (sha256 is still checked).
    #[arg(long)]
    allow_unsigned: bool,
}

impl RepoArgs {
    fn resolve(self) -> anyhow::Result<(consolier_registry::Repo, consolier_registry::Verifier)> {
        let repo = self
            .repository
            .or_else(|| std::env::var("CONSOLIER_PLUGIN_REPOSITORY").ok())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "no registry configured: --repository or $CONSOLIER_PLUGIN_REPOSITORY"
                )
            })?;
        let mut pubkeys = self.pubkeys;
        if pubkeys.is_empty()
            && let Ok(k) = std::env::var("CONSOLIER_PLUGIN_PUBKEY")
        {
            pubkeys.push(k);
        }
        let verifier = consolier_registry::Verifier::new(&pubkeys, self.allow_unsigned)?;
        Ok((consolier_registry::Repo(repo), verifier))
    }
}

fn parse_kv(s: &str) -> Result<(String, String), String> {
    s.split_once('=')
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .ok_or_else(|| format!("expected key=value, got {s:?}"))
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(64)
        }
    }
}

fn run() -> anyhow::Result<ExitCode> {
    let cli = Cli::parse();
    let cmd = match cli.cmd {
        Some(Cmd::Demo) | None => {
            let demo = cli.cmd.is_some();
            if demo && !std::io::stdout().is_terminal() {
                anyhow::bail!("the demo needs a terminal to draw in");
            }
            // TUI: logs go to the in-app drawer (F12) and the log file — never
            // to the terminal, which the TUI owns.
            let buffer = std::sync::Arc::new(consolier_core::obs::LogBuffer::default());
            init_logging(Some(buffer.clone()), false);
            return match demo {
                true => tokio_main(cmd_demo(buffer)),
                false => tokio_main(cmd_tui(cli.deck, cli.profile, buffer)),
            };
        }
        Some(cmd) => cmd,
    };
    // Headless: stderr like any CLI, plus the log file.
    init_logging(None, true);
    match cmd {
        Cmd::Demo => unreachable!("handled above"),
        Cmd::Validate { deck, profile } => cmd_validate(&deck, profile.as_deref()),
        Cmd::Schema { out } => {
            for name in consolier::write_schemas(out.as_deref())? {
                eprintln!("wrote {name}");
            }
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Run {
            procedure,
            section,
            include_destructive,
            deck,
            profile,
            params,
            json,
            md,
            junit,
        } => match (procedure, section) {
            (Some(procedure), None) => {
                tokio_main(cmd_run(procedure, deck, profile, params, json, md, junit))
            }
            (None, Some(section)) => tokio_main(cmd_run_section(
                section,
                include_destructive,
                deck,
                profile,
                json,
                md,
                junit,
            )),
            _ => anyhow::bail!("pass a procedure name or --section"),
        },
        Cmd::View {
            view,
            deck,
            profile,
        } => tokio_main(cmd_view(view, deck, profile)),
        Cmd::Doctor { deck } => cmd_doctor(&deck),
        Cmd::Plugin(cmd) => tokio_main(cmd_plugin(cmd)),
        Cmd::Deck(DeckCmd::New { name, template }) => cmd_deck_new(&name, &template),
        Cmd::ManPage => {
            use clap::CommandFactory;
            clap_mangen::Man::new(Cli::command()).render(&mut std::io::stdout())?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn cmd_deck_new(dir: &Path, template: &str) -> anyhow::Result<ExitCode> {
    if dir.exists() {
        anyhow::bail!("{} already exists", dir.display());
    }
    let deck_name = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "my-deck".into());
    let files: Vec<(&str, String)> = match template {
        "starter" => vec![
            (
                "deck.yaml",
                format!(
                    "name: {deck_name}
spec_version: 0
profiles:
  defaults: {{}}
"
                ),
            ),
            ("welcome.yaml", STARTER_SECTION.to_string()),
        ],
        "linux-host" => LINUX_HOST_TEMPLATE
            .iter()
            .map(|(n, c)| (*n, c.to_string()))
            .collect(),
        "demo" => consolier::templates::DEMO
            .iter()
            .map(|(n, c)| (*n, c.to_string()))
            .collect(),
        "kubernetes" => consolier::templates::KUBERNETES
            .iter()
            .map(|(n, c)| (*n, c.to_string()))
            .collect(),
        "cloudflare" => consolier::templates::CLOUDFLARE
            .iter()
            .map(|(n, c)| (*n, c.to_string()))
            .collect(),
        other => {
            anyhow::bail!(
                "unknown template {other:?} (starter, demo, linux-host, kubernetes, cloudflare)"
            )
        }
    };
    std::fs::create_dir_all(dir)?;
    for (name, content) in files {
        std::fs::write(dir.join(name), content)?;
    }
    println!("created {} ({template} template)", dir.display());
    println!(
        "next: consolier validate --deck {0}   then: consolier --deck {0}",
        dir.display()
    );
    Ok(ExitCode::SUCCESS)
}

const STARTER_SECTION: &str = r#"section: Welcome
doc: A first section. Views show live data; procedures run steps with verdicts.
views:
  - name: Hello
    refresh: 5s
    sources:
      now: {exec: {cmd: ["date", "+%H:%M:%S"]}}
      disk: {exec: {cmd: ["df", "-h", "/"]}}
    layout:
      direction: vertical
      children:
        - size: "3"
          widget: {type: text, from: now}
        - widget: {type: log, from: disk}
procedures:
  - name: ping
    doc: Is a host reachable? (edit me)
    params:
      - {name: host, type: string, default: "example.com"}
    steps:
      - id: dns
        net: {op: dns, target: "{{ params.host }}"}
      - assert: '.steps.dns.addresses | length > 0'
        fail: "{{ params.host }} did not resolve"
"#;

const LINUX_HOST_TEMPLATE: &[(&str, &str)] = &[
    (
        "deck.yaml",
        include_str!("../../../decks/linux-host/deck.yaml"),
    ),
    (
        "system.yaml",
        include_str!("../../../decks/linux-host/system.yaml"),
    ),
    (
        "services.yaml",
        include_str!("../../../decks/linux-host/services.yaml"),
    ),
    (
        "storage.yaml",
        include_str!("../../../decks/linux-host/storage.yaml"),
    ),
    (
        "network.yaml",
        include_str!("../../../decks/linux-host/network.yaml"),
    ),
    (
        "updates.yaml",
        include_str!("../../../decks/linux-host/updates.yaml"),
    ),
    (
        "logs.yaml",
        include_str!("../../../decks/linux-host/logs.yaml"),
    ),
];

async fn cmd_plugin(cmd: PluginCmd) -> anyhow::Result<ExitCode> {
    let data_dir = consolier_plugin::plugin_data_dir()
        .ok_or_else(|| anyhow::anyhow!("cannot locate the plugin directory (no HOME)"))?;
    match cmd {
        PluginCmd::Install { name, repo } => {
            let (repo, verifier) = repo.resolve()?;
            let (name, version) = match name.split_once('@') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (name, None),
            };
            let (binary, version) =
                consolier_registry::install(&repo, &verifier, &name, version.as_deref(), &data_dir)
                    .await?;
            println!("installed {name} {version} at {}", binary.display());
            println!("next: review and approve it with `consolier plugin approve {name}`");
            Ok(ExitCode::SUCCESS)
        }
        PluginCmd::Remove { name } => {
            consolier_registry::remove(&data_dir, &name)?;
            println!("removed {name}");
            Ok(ExitCode::SUCCESS)
        }
        PluginCmd::Update { repo } => {
            let (repo, verifier) = repo.resolve()?;
            let updated = consolier_registry::update(&repo, &verifier, &data_dir).await?;
            if updated.is_empty() {
                println!("everything is current");
            }
            for (name, from, to) in updated {
                println!("updated {name}: {from} -> {to}");
            }
            Ok(ExitCode::SUCCESS)
        }
        PluginCmd::Mirror { dir, repo } => {
            let (repo, _) = repo.resolve()?;
            let files = consolier_registry::mirror(&repo, &dir).await?;
            println!("mirrored {files} file(s) into {}", dir.display());
            Ok(ExitCode::SUCCESS)
        }
        PluginCmd::Approve { name, yes } => {
            let Some(binary) = consolier_plugin::PluginManager::find_binary(&name) else {
                anyhow::bail!(
                    "plugin {name:?} is not installed (no consolier-plugin-{name} found)"
                );
            };
            let handle = consolier_plugin::PluginHandle::spawn(
                &name,
                &binary,
                consolier_core::Redactor::default(),
            )
            .await?;
            println!(
                "{} v{} — {}
declared permissions:
{}",
                consolier_plugin::proto::printable(&handle.manifest.name),
                consolier_plugin::proto::printable(&handle.manifest.version),
                binary.display(),
                handle.manifest.permissions.describe(),
            );
            if !yes {
                use std::io::Write;
                print!("approve {name}? [y/N] ");
                let _ = std::io::stdout().flush();
                let mut answer = String::new();
                let _ = std::io::stdin().read_line(&mut answer);
                match answer.trim().to_ascii_lowercase().as_str() {
                    "y" | "yes" => {}
                    _ => {
                        println!("not approved");
                        return Ok(ExitCode::FAILURE);
                    }
                }
            }
            let path = consolier_plugin::approve_plugin(&name)?;
            println!("approved (recorded in {})", path.display());
            Ok(ExitCode::SUCCESS)
        }
        PluginCmd::List => {
            let approved = consolier_plugin::approved_plugins();
            if let Some(dir) = consolier_plugin::plugin_data_dir()
                && dir.is_dir()
            {
                for entry in std::fs::read_dir(&dir)?.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let mark = if approved.contains(&name) {
                        "approved"
                    } else {
                        "NOT approved"
                    };
                    println!("{name}  (installed, {mark})");
                }
            }
            for name in &approved {
                if consolier_plugin::PluginManager::find_binary(name).is_some_and(|p| {
                    !p.starts_with(consolier_plugin::plugin_data_dir().unwrap_or_default())
                }) {
                    println!("{name}  (on $PATH, approved)");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn tokio_main<F: Future<Output = anyhow::Result<ExitCode>>>(f: F) -> anyhow::Result<ExitCode> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(f)
}

fn cmd_validate(deck: &Path, profile: Option<&str>) -> anyhow::Result<ExitCode> {
    let outcome = consolier::validate_deck(deck, profile)?;
    for d in &outcome.diagnostics {
        eprintln!("{d}");
    }
    let errors = outcome.errors().count();
    let deck = &outcome.deck;
    let views: usize = deck.sections.iter().map(|s| s.section.views.len()).sum();
    let procs: usize = deck
        .sections
        .iter()
        .map(|s| s.section.procedures.len())
        .sum();
    println!(
        "{}: {} section(s), {views} view(s), {procs} procedure(s) — {}",
        deck.meta.name,
        deck.sections.len(),
        if errors == 0 {
            "OK".to_string()
        } else {
            format!("{errors} error(s)")
        }
    );
    Ok(if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Validate first — never run a broken deck.
/// A deck that can run, its profile, and what masks its secrets.
type Prepared = (
    consolier_spec::Deck,
    serde_json::Value,
    consolier_core::Redactor,
);

fn load_checked(deck_dir: &Path, profile: Option<&str>) -> anyhow::Result<Prepared> {
    prepare(consolier::validate_deck(deck_dir, profile)?, profile)
}

/// Turn a checked deck into one that can run: no errors, and its profile and
/// connections filled in.
fn prepare(outcome: consolier::ValidateOutcome, profile: Option<&str>) -> anyhow::Result<Prepared> {
    let errors: Vec<String> = outcome.errors().map(ToString::to_string).collect();
    if !errors.is_empty() {
        anyhow::bail!("deck has errors:\n{}", errors.join("\n"));
    }
    let mut deck = outcome.deck;
    let mut profile =
        consolier_spec::resolve_profile(&deck, profile).map_err(|e| anyhow::anyhow!(e))?;
    if let Some(needs) = unmet_by_deck(&deck) {
        anyhow::bail!("this deck {needs}");
    }
    let mut secrets = consolier_core::resolve_refs(&mut profile).map_err(|e| anyhow::anyhow!(e))?;
    secrets.extend(consolier::resolve_connections(&mut deck)?);
    Ok((deck, profile, consolier_core::Redactor::new(secrets)))
}

/// Why the deck cannot open on this machine, if so.
fn unmet_by_deck(deck: &consolier_spec::Deck) -> Option<String> {
    let requires = deck.meta.requires.as_ref()?;
    let missing = consolier_core::missing_requirements(
        &requires.commands,
        &requires.env,
        &requires.plugins,
        |name| consolier_plugin::PluginManager::find_binary(name).is_some(),
    );
    (!missing.is_empty()).then(|| format!("needs {}", missing.join("; ")))
}

async fn cmd_run(
    procedure: String,
    deck_dir: PathBuf,
    profile: Option<String>,
    params: Vec<(String, String)>,
    json_out: Option<PathBuf>,
    md_out: Option<PathBuf>,
    junit_out: Option<PathBuf>,
) -> anyhow::Result<ExitCode> {
    let (deck, profile, redact) = load_checked(&deck_dir, profile.as_deref())?;
    let proc = consolier::find_procedure(&deck, &procedure)
        .ok_or_else(|| anyhow::anyhow!("no procedure named {procedure:?} in this deck"))?
        .clone();
    let params = consolier::build_params(&proc, &params)?;

    let registry = full_registry(redact.clone());
    let cancel = CancellationToken::new();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    let printer = tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            match ev {
                RunEvent::StepStarted { index, id } => {
                    eprintln!(
                        "── step {}{}",
                        index + 1,
                        id.map(|i| format!(" [{i}]")).unwrap_or_default()
                    );
                }
                RunEvent::Output { line, .. } => println!("{line}"),
                RunEvent::StepFinished(step) => {
                    eprintln!(
                        "   {}{}",
                        step.verdict,
                        step.message.map(|m| format!(" — {m}")).unwrap_or_default()
                    );
                }
                RunEvent::Finished { .. } => {}
            }
        }
    });

    let ctrlc_cancel = cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            ctrlc_cancel.cancel();
        }
    });

    let report = consolier_core::run_procedure(
        &registry,
        &deck,
        &proc,
        RunOptions {
            profile,
            params,
            events: Some(tx),
            cancel,
            redact,
        },
    )
    .await;
    let _ = printer.await;

    eprintln!(
        "{}: {} ({:.2}s)",
        report.procedure,
        report.verdict,
        report.duration.as_secs_f64()
    );
    if let Some(path) = json_out {
        write_out(&path, &(serde_json::to_string_pretty(&report)? + "\n"))?;
    }
    if let Some(path) = md_out {
        write_out(&path, &to_markdown(&report))?;
    }
    if let Some(path) = junit_out {
        let wrapper = consolier_core::SectionReport {
            section: report.procedure.clone(),
            verdict: report.verdict,
            reports: vec![report.clone()],
            duration: report.duration,
        };
        write_out(&path, &consolier_core::to_junit(&wrapper))?;
    }
    if let Ok(path) = consolier_core::save_history(&report) {
        eprintln!("history: {}", path.display());
    }
    Ok(ExitCode::from(exit_code(report.verdict)))
}

async fn cmd_run_section(
    section: String,
    include_destructive: bool,
    deck_dir: PathBuf,
    profile: Option<String>,
    json_out: Option<PathBuf>,
    md_out: Option<PathBuf>,
    junit_out: Option<PathBuf>,
) -> anyhow::Result<ExitCode> {
    let (deck, profile, redact) = load_checked(&deck_dir, profile.as_deref())?;
    if !deck.sections.iter().any(|ls| ls.section.section == section) {
        let known: Vec<&String> = deck.sections.iter().map(|ls| &ls.section.section).collect();
        anyhow::bail!("no section named {section:?} (sections: {known:?})");
    }
    let registry = full_registry(redact.clone());
    let cancel = CancellationToken::new();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    let printer = tokio::spawn(async move {
        use consolier_core::SectionEvent;
        while let Some(ev) = rx.recv().await {
            match ev {
                SectionEvent::ProcedureStarted { index, name } => {
                    eprintln!("━━ [{}] {name}", index + 1);
                }
                SectionEvent::Run(RunEvent::Output { line, .. }) => println!("{line}"),
                SectionEvent::Run(_) => {}
                SectionEvent::ProcedureFinished {
                    verdict, reason, ..
                } => match reason {
                    Some(reason) => eprintln!("   {verdict} — {reason}"),
                    None => eprintln!("   {verdict}"),
                },
            }
        }
    });

    let ctrlc_cancel = cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            ctrlc_cancel.cancel();
        }
    });

    let report = consolier_core::run_section(
        &registry,
        &deck,
        &section,
        consolier_core::SectionOptions {
            profile,
            include_destructive,
            events: Some(tx),
            cancel,
            redact,
        },
    )
    .await;
    let _ = printer.await;

    eprintln!(
        "section {}: {} ({} procedure(s), {:.2}s)",
        report.section,
        report.verdict,
        report.reports.len(),
        report.duration.as_secs_f64()
    );
    if let Some(path) = json_out {
        write_out(&path, &(serde_json::to_string_pretty(&report)? + "\n"))?;
    }
    if let Some(path) = md_out {
        write_out(&path, &consolier_core::section_to_markdown(&report))?;
    }
    if let Some(path) = junit_out {
        write_out(&path, &consolier_core::to_junit(&report))?;
    }
    Ok(ExitCode::from(exit_code(report.verdict)))
}

async fn cmd_view(
    view: String,
    deck_dir: PathBuf,
    profile: Option<String>,
) -> anyhow::Result<ExitCode> {
    let (deck, profile, redact) = load_checked(&deck_dir, profile.as_deref())?;
    let v = consolier::find_view(&deck, &view)
        .ok_or_else(|| anyhow::anyhow!("no view named {view:?} in this deck"))?
        .clone();
    let registry = full_registry(redact.clone());
    let snapshot = consolier_core::snapshot_view(&registry, &deck, &v, &profile, &redact).await;
    println!("{}", serde_json::to_string_pretty(&snapshot)?);
    Ok(ExitCode::SUCCESS)
}

fn write_out(path: &PathBuf, text: &str) -> anyhow::Result<()> {
    if path.as_os_str() == "-" {
        print!("{text}");
    } else {
        std::fs::write(path, text)?;
        eprintln!("wrote {}", path.display());
    }
    Ok(())
}

async fn cmd_tui(
    deck_dir: PathBuf,
    profile: Option<String>,
    logs: std::sync::Arc<consolier_core::obs::LogBuffer>,
) -> anyhow::Result<ExitCode> {
    open_tui(load_checked(&deck_dir, profile.as_deref())?, logs).await
}

async fn cmd_demo(
    logs: std::sync::Arc<consolier_core::obs::LogBuffer>,
) -> anyhow::Result<ExitCode> {
    let deck = consolier_spec::deck_from_files("demo", consolier::templates::DEMO)?;
    open_tui(prepare(consolier::check_deck(deck, None), None)?, logs).await
}

async fn open_tui(
    (deck, profile, redact): Prepared,
    logs: std::sync::Arc<consolier_core::obs::LogBuffer>,
) -> anyhow::Result<ExitCode> {
    let registry = full_registry(redact.clone());
    consolier_tui::run_tui(deck, profile, registry, redact, logs).await?;
    Ok(ExitCode::SUCCESS)
}

/// Per-sink filtering. The TUI drawer's ring buffer ALWAYS captures ≥DEBUG —
/// its `l` filter must be complete over everything the app can say, so no
/// env var may starve it. `$CONSOLIER_LOG` (default `info`) governs only the
/// persistent sinks: the log file and, when headless, stderr.
fn init_logging(ring: Option<std::sync::Arc<consolier_core::obs::LogBuffer>>, stderr: bool) {
    use tracing_subscriber::Layer;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let env_filter = || {
        tracing_subscriber::EnvFilter::try_from_env("CONSOLIER_LOG")
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"))
    };
    let file = consolier_core::obs::log_file_path().and_then(|path| {
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    });
    let registry = tracing_subscriber::registry()
        .with(ring.map(|buffer| {
            consolier_core::obs::RingLayer(buffer)
                .with_filter(tracing_subscriber::filter::LevelFilter::DEBUG)
        }))
        .with(file.map(|f| {
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(std::sync::Mutex::new(f))
                .with_filter(env_filter())
        }))
        .with(stderr.then(|| {
            tracing_subscriber::fmt::layer()
                .without_time()
                .with_target(false)
                .with_writer(std::io::stderr)
                .with_filter(env_filter())
        }));
    let _ = registry.try_init();
}

fn cmd_doctor(deck_dir: &Path) -> anyhow::Result<ExitCode> {
    println!("consolier {}", *VERSION);
    let registry = full_registry(consolier_core::Redactor::default());
    println!("connectors: {}", registry.kinds().join(", "));

    match consolier::validate_deck(deck_dir, None) {
        Ok(outcome) => {
            let errors = outcome.errors().count();
            println!(
                "deck: {} at {} — {}",
                outcome.deck.meta.name,
                deck_dir.display(),
                if errors == 0 {
                    "valid".into()
                } else {
                    format!("{errors} error(s), run `consolier validate`")
                }
            );
            print_missing(&outcome.deck, &registry);
        }
        Err(e) => println!("deck: none usable at {} ({e:#})", deck_dir.display()),
    }

    let kubeconfig = std::env::var("KUBECONFIG").ok().filter(|s| !s.is_empty());
    let default_kc = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".kube/config"));
    match (&kubeconfig, &default_kc) {
        (Some(path), _) => println!("kubeconfig: $KUBECONFIG={path}"),
        (None, Some(path)) if path.is_file() => println!("kubeconfig: {}", path.display()),
        _ if std::env::var("KUBERNETES_SERVICE_HOST").is_ok() => {
            println!("kubeconfig: in-cluster service account")
        }
        _ => println!("kubeconfig: none found (kubernetes connector will fail)"),
    }

    match consolier_core::obs::log_file_path() {
        Some(path) => println!(
            "log file: {} ($CONSOLIER_LOG filters it, default info; the F12 drawer always captures ≥DEBUG)",
            path.display()
        ),
        None => println!("log file: none (no HOME)"),
    }
    let term = std::env::var("TERM").unwrap_or_default();
    let colorterm = std::env::var("COLORTERM").unwrap_or_default();
    println!("terminal: TERM={term} COLORTERM={colorterm}");
    Ok(ExitCode::SUCCESS)
}

/// What the deck and its procedures require and this machine does not have.
fn print_missing(deck: &consolier_spec::Deck, registry: &consolier_core::Registry) {
    let of_the_deck = unmet_by_deck(deck);
    let of_the_deck = of_the_deck.map(|needs| format!("this deck {needs}; it does not open here"));
    let procedures = deck.sections.iter().flat_map(|s| &s.section.procedures);
    let of_procedures = procedures.filter_map(|p| {
        let needs = consolier_core::unmet(registry, p)?;
        Some(format!("procedure {} {needs}; it is skipped here", p.name))
    });
    let mut missing: Vec<String> = of_the_deck.into_iter().chain(of_procedures).collect();
    if missing.is_empty() {
        missing.push("nothing is missing".into());
    }
    for line in missing {
        println!("requires: {line}");
    }
}

/// Built-ins plus the plugin router (approved plugins only).
fn full_registry(redact: consolier_core::Redactor) -> consolier_core::Registry {
    let mut registry = consolier_connectors::builtin_registry();
    let manager = std::sync::Arc::new(consolier_plugin::PluginManager::new(redact));
    registry.register(std::sync::Arc::new(consolier_plugin::PluginRouter::new(
        manager,
        consolier_plugin::approved_plugins(),
    )));
    registry
}
