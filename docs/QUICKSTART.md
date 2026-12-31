# consolier in 5 minutes

## Install

From a release (Linux x86_64, macOS arm64):

```sh
curl -fsSL https://raw.githubusercontent.com/ekiourk/consolier/master/scripts/install.sh | sh
```

The installer checks the sha256 of what it downloads, and stops if the
checksum is missing or wrong. When `minisign` is on your PATH it also requires
a valid signature. Without `minisign` it warns that the signature was not
checked and continues, so install `minisign` first if you want that check. The
signing key:

```
RWRdK3kFAxrzQXq9OTTXSqw6if1IJ9HW2BXdKONDdTpPiWM3yX3nL30R
```

Or from source: `cargo install --path crates/consolier` (Rust ≥ 1.88).

### Try a version that is not released

Every pull request and every change on `master` gets a Linux x86_64 build:

1. Sign in to GitHub, open [the CI runs](https://github.com/ekiourk/consolier/actions/workflows/ci.yml)
   and choose one. From a pull request, open **Checks**, then **ci**.
2. Download `consolier-linux-…` under **Artifacts**. It is kept for 14 days.
3. Unpack the zip and the `.tar.gz` in it, and run `./consolier demo`.

`./consolier --version` shows the pull request or branch, and the commit. These
builds are **not signed**, and one from a pull request contains code that may
not have been reviewed: run it only if you trust its author.

## Take the tour

```sh
consolier demo
```

It opens a deck with made-up data: dashboards, forms, and every way a run can
end. Nothing on your computer is changed, and no network is needed. To read or
edit its YAML, make a copy: `consolier deck new tour --template demo`.

## Your first deck

```sh
consolier deck new mydeck          # a minimal deck: one view, one procedure
consolier validate --deck mydeck   # schema + references + jq/template checks
consolier --deck mydeck            # the TUI
```

In the TUI: `↑↓`/`jk` move, `enter` opens, `ctrl+p` jumps anywhere,
`a` runs a whole section, `q` quits. On a view: `r` refreshes, `/` filters
tables, `s`/`S` sorts, and the bottom bar lists the action keys. `?` explains
all the keys and signs of a screen.

The same deck runs headless, with CI-ready exit codes (0 OK/WARN, 1 FAIL,
2 ERROR, 3 if everything was skipped, 64 if nothing could run, such as when the
deck has an error or needs something this machine does not have):

```sh
consolier run ping --deck mydeck --param host=example.com
consolier run --section Welcome --deck mydeck --junit report.xml
```

## A deck for a real machine

`consolier deck new host --template linux-host` scaffolds the complete
dogfood deck: systemd units with restart/stop/log actions, disks, network
checks (dns/tcp/tls expiry), pending updates, journal. All of it comes from
YAML you can read in ten minutes and edit in one.

`consolier doctor --deck host` lists the commands and variables that the deck
needs and your machine does not have, such as `smartctl` for the health of the
disks. Procedures that need them are skipped, and the rest works.

## A deck for a service in Kubernetes

```sh
consolier deck new shop --template kubernetes
```

One screen for one service: whether its pods and deployments are healthy, the
details of the selected pod, and the recent warnings of its namespace. `l`
shows a pod's logs. `x` restarts a deployment after asking, and waits until the
new pods are ready; this needs `kubectl`.

Fill in the three settings at the top of `shop/deck.yaml` first: the context,
the namespace, and the label that your pods and deployments share. Then run
`consolier --deck shop`.

## A deck for a website behind Cloudflare

```sh
consolier deck new edge --template cloudflare
```

The requests and errors of the last day, the pages that fail, and the DNS
records. `x` clears the cache after asking. It needs Cloudflare's `cf` command
and uses its login, so run `cf auth login` once. Fill in the id of your domain in
`edge/deck.yaml` first; `cf zones list` shows it. If your login has several
accounts, fill in the account too.

## Point it at your own systems

Declare connections in `deck.yaml` and call them from steps:

```yaml
connections:
  prod-db: {type: postgres, url: "postgres://ops:${env:DB_PASSWORD}@db.internal/app"}
  api: {type: http, base_url: "https://api.internal", bearer: "${file:/run/secrets/token}"}
  cluster: {type: kubernetes, context: prod}
```

consolier resolves `${env:}` / `${file:}` / `${cmd:}` values at load and
redacts them from every output and report. See docs/SPEC.md for the whole spec,
docs/PLUGINS.md for extending consolier with plugins in any language.
