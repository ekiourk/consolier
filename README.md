# consolier

A declarative operations console for the terminal. A directory of YAML — a **deck** —
becomes a full TUI: a menu tree of live views and parameterised procedures that talk to
running systems through built-in connectors (exec, net, http, kubernetes, sql, grpc) and
plugins. One small static binary; no server, no daemon, no lock-in to any platform.

Status: release candidate — spec, engine, TUI, six connectors
(exec/net/http/sql/kubernetes/grpc), secret redaction, section runs with
JUnit export, and a plugin system (any language) with a signed registry.

```sh
consolier deck new mydeck      # scaffold a deck
consolier --deck mydeck        # the TUI
consolier run --section Welcome --deck mydeck --junit report.xml   # headless
```

Start at [docs/QUICKSTART.md](docs/QUICKSTART.md); the whole spec is
[docs/SPEC.md](docs/SPEC.md); plugins are [docs/PLUGINS.md](docs/PLUGINS.md).
The shipped [`decks/linux-host`](decks/linux-host) deck operates a plain Linux
machine and doubles as the spec's conformance suite.
