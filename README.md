# consolier

A declarative operations console for the terminal. A directory of YAML — a **deck** —
becomes a full TUI: a menu tree of live views and parameterised procedures that talk to
running systems through built-in connectors (exec, net, http, kubernetes, sql, grpc) and
plugins. One small static binary; no server, no daemon, no lock-in to any platform.

Status: release candidate — spec, engine, TUI, six connectors
(exec/net/http/sql/kubernetes/grpc), secret redaction, section runs with
JUnit export, and a plugin system (any language) with a signed registry.

```sh
consolier demo                 # a tour with made-up data
consolier deck new mydeck      # scaffold a deck
consolier --deck mydeck        # the TUI
consolier run --section Welcome --deck mydeck --junit report.xml   # headless
```

Release artifacts are signed with [minisign](https://jedisct1.github.io/minisign/).
The public key, also embedded in the installer, is:

```
RWRdK3kFAxrzQXq9OTTXSqw6if1IJ9HW2BXdKONDdTpPiWM3yX3nL30R
```

Documentation lives in [`docs/`](docs/) as plain Markdown, written once and
rendered three ways: as [a web book](https://ekiourk.github.io/consolier/),
inside the app (press `?`), and as the generated man page. Start with
[Quickstart](docs/QUICKSTART.md) and [Philosophy](docs/PHILOSOPHY.md).
[CHANGELOG.md](CHANGELOG.md) lists what changed and what to do when upgrading.
The [`decks/demo`](decks/demo) deck shows every widget, input type and outcome;
`consolier demo` opens it. [`decks/kubernetes`](decks/kubernetes) follows one service in a cluster. The
shipped [`decks/linux-host`](decks/linux-host) deck operates a plain Linux
machine and doubles as the spec's conformance suite.
