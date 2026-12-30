# consolier

**The console for your service.** Your service runs in a cluster, reports to a
metrics server and keeps its data in a database. consolier puts what matters
from all of them on one screen, with the actions that fix it. You describe that
screen in YAML and share it with your team in git.

## Orders are slow

The screen of the `orders` service shows three red checks: orders take two
seconds, thousands are waiting, and a pod is not ready. The table shows which
one: the worker.

1. Select the worker and press `l`. Its logs say that it lost the connection
   to the database.
2. Press `x` and confirm. The worker is replaced.
3. Watch the queue get shorter, until all three checks are green.

Half a minute after the restart, it looks like this:

```text
┌──────────────────────────┐┌──────────────────────────┐┌──────────────────────────┐
│   FAIL  orders are fast  ││   FAIL  queue is short   ││  OK  all pods are ready  │
└──────────────────────────┘└──────────────────────────┘└──────────────────────────┘
┌ response_time (606.00) ────────────────┐┌ waiting (547.00) ──────────────────────┐
│2330.8│⣀⣀⣀⡀     ⣀                       ││2594.1│⣀⣀⣀⣀⣀⣀⣀⣀⣀⣀                       │
│      │   ⠈⠉⠉⠉⠉⠉ ⢣                      ││      │          ⢣                      │
│      │           ⠣⢄⡀                   ││      │           ⠣⢄⡀                   │
│      │             ⠈⠒⢄                 ││      │             ⠈⠒⢄                 │
│      │                ⠉⠢⢄              ││      │                ⠉⠒⠤⣀             │
│      │                   ⠉⠒⠤⣀          ││      │                    ⠉⠢⢄          │
│      │                       ⠉⠒⠤⣀      ││      │                       ⠉⠒⠤⣀      │
│      │                           ⠑⢄    ││      │                           ⠑⠢⡀   │
│      │                             ⠉⠢⢄⡀││      │                             ⠈⠢⢄⡀│
│449.2 │                                ⠈││360.9 │                                ⠈│
└────────────────────────────────────────┘└────────────────────────────────────────┘
┌ pods (3/3) ──────────────────────────────────────────────────────────────────────┐
│name                                     ready               started              │
│orders-api-5d8b6-h4vzn                   true                3d                   │
│orders-api-5d8b6-w9rlf                   true                3d                   │
│orders-worker-7f9c4-m2xkd                true                31s                  │
└──────────────────────────────────────────────────────────────────────────────────┘
 esc back   jk move   r refresh   s/S sort   l logs   x restart-worker
```

Try it yourself. The data is made up, so you need no cluster:

```sh
git clone https://github.com/ekiourk/consolier
consolier --deck consolier/decks/orders
```

The view behind that screen, as it looks with real systems:

```yaml
section: Orders
views:
  - name: Orders
    refresh: 2s
    sources:
      pods:
        kubernetes: {conn: cluster, op: list, kind: Pod, selector: app=orders}
        transform: >-
          [.items[] | {name: .metadata.name, started: .status.startTime,
          ready: any(.status.conditions[]?; .type == "Ready" and .status == "True")}]
      response_time:
        http: {conn: metrics, url: /api/v1/query?query=orders_response_ms}
        transform: .json.data.result[0].value[1] | tonumber
      waiting:
        sql: {conn: shop, query: "select count(*) as n from orders where state = 'new'"}
        transform: .rows[0].n
    layout:
      direction: vertical
      children:
        - size: "3"
          direction: horizontal
          children:
            - widget: {type: status, label: orders are fast, assert: .response_time < 500}
            - widget: {type: status, label: queue is short, assert: .waiting < 100}
            - widget: {type: status, label: all pods are ready, assert: '.pods | all(.ready)'}
        - direction: horizontal
          children:
            - widget: {type: chart, from: response_time}
            - widget: {type: chart, from: waiting}
        - size: "6"
          widget:
            type: table
            from: pods
            columns: [name, ready, {name: started, show: age}]
            highlight: {when: '.ready | not', style: fail}
    actions:
      - {key: l, run: logs, params: {pod: "{{ row.name }}"}}
      - {key: x, run: restart-worker}
```

The addresses of the three systems are in the deck's `deck.yaml`. The actions
`logs` and `restart-worker` are procedures: a few more lines of YAML, which also
run without the screen, from cron or CI.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/ekiourk/consolier/master/scripts/install.sh | sh
```

For Linux x86_64 and macOS arm64. It is one program, with no server and no
daemon. [Quickstart](docs/QUICKSTART.md) has the other ways to install it, and
your first deck.

## What it is

A directory of YAML — a **deck** — becomes a full TUI: a menu tree of live views and
parameterised procedures that talk to running systems through built-in connectors
(exec, net, http, kubernetes, sql, grpc) and plugins. There is no lock-in to any platform.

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
`consolier demo` opens it. [`decks/orders`](decks/orders) is the story above.
[`decks/kubernetes`](decks/kubernetes) follows one service in a cluster. The
shipped [`decks/linux-host`](decks/linux-host) deck operates a plain Linux
machine and doubles as the spec's conformance suite.
