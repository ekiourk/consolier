# consolier

A declarative operations console for the terminal. A directory of YAML — a **deck** —
becomes a full TUI: a menu tree of live views and parameterised procedures that talk to
running systems through built-in connectors (exec, net, http, kubernetes, sql, grpc) and
plugins. One small static binary; no server, no daemon, no lock-in to any platform.

Status: pre-alpha (M0 — spec, validation, and schema only; no TUI yet).

```sh
consolier validate --deck decks/linux-host   # check a deck against the spec
consolier schema --out schema                # emit JSON Schemas for editor completion
```

The shipped [`decks/linux-host`](decks/linux-host) deck operates a plain Linux machine
and doubles as the spec's conformance suite.
