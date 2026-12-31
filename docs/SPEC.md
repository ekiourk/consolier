# The deck spec (v0)

A **deck** is a directory: `deck.yaml` plus section files matched by its
`includes` globs (default `*.yaml`). Machine-readable schemas live in
`schema/` (`consolier schema` regenerates them; point your editor at them for
completion). This page is the human tour.

Design rule: the spec describes **a UI and the data feeding it**. Control flow
stops at `when` and `for_each`; anything smarter belongs in a script, a
service endpoint, or a plugin.

## deck.yaml

| field | what |
|---|---|
| `name`, `version`, `doc` | identity |
| `spec_version` | 0 while pre-1.0 |
| `includes` | globs for section files |
| `profiles` | named overlays; `defaults` is the base, `--profile X` deep-merges X over it |
| `connections` | named typed endpoints (below) |
| `requires` | `{plugins: [...], env: [...], commands: [...]}`; what the deck needs of the machine; it does not open or run without (below) |
| `theme` | `{palette: {ok/warn/fail/skip/muted/accent: color}}` |

Connections: `kubernetes` (context, namespace, kubeconfig), `postgres` (url),
`sqlite` (path), `http` (base_url, headers, bearer, ca_bundle), `grpc`
(endpoint, tls, descriptor_set). Relative `descriptor_set`/`ca_bundle` paths
are deck-relative. Any string may use `${env:VAR}`, `${file:/path}`,
`${cmd:command}`: consolier resolves them once at load and redacts them
everywhere after. Redaction matches the secret text, each line of a
multi-line secret, and its JSON-escaped form. Secrets — and lines inside
multi-line secrets — shorter than four characters are not redacted:
masking them would shred ordinary output, so use longer secrets. Other
encodings (URL/base64 escaping, language-specific reprs such as
Python's) are not covered. Object keys are not masked (that would
misalign tables and rename report fields); don't use secrets as keys.

## Sections

```yaml
section: Storage / Disks     # "/" nests in the menu tree
doc: ...
views: [...]
procedures: [...]
```

## Views

A view has named `sources` (connector calls, refreshed together), a `layout`
tree, and row-aware `actions`.

- `refresh`: `manual` or a duration (`5s`).
- `sources`: each is a connector call with an optional `transform` and
  `timeout`. Without a `timeout` it is stopped after 30 seconds. The same goes
  for `choices_from`. Up to 8 sources are fetched at the same time, in no
  fixed order, so a source must not rely on another having run first. `plugin`
  sources are fetched one after another. Waiting for a turn does not count
  towards a source's `timeout`.
- `layout`: nested `{direction, size, children}` splits; leaves are widgets.
  `size` is `"60%"` or a cell count; unsized nodes share the remainder.
- widget `from` bindings are `source-name [| jq]`; the jq half sees
  `$selected`, the focused table's selected row index in the original
  (pre-filter, pre-sort) source array. Bindings run on the raw source
  values (masking happens only when drawing), so a binding that slices
  a secret — e.g. `.token[0:6]` — will show that piece.
- widgets: `table` (columns, filter, sort, highlight `{when: jq-over-row,
  style: token}`), `keyvalue`, `log`, `text`/`markdown`, `gauge`
  (max, label), `sparkline`/`chart` (history N, fed each refresh), `tree`,
  `status` (`assert` jq over the sources object → OK/WARN/FAIL badge),
  `tabs` (`[{name, layout}]`).
- actions: `{key, run: procedure-name, params: {k: "{{ row.field }}"},
  confirm, doc}`. Pressing the key opens the procedure's form, prefilled from the
  selected row. With `confirm: true` it asks before the procedure runs. That is
  only for this action: the menu, the palette and run-all do not ask. If a
  procedure must always ask, mark it `destructive`. The key is one character, and
  each action of a view needs its own. `j`, `k`, `q` and `?` always do what they do
  in every view, so `consolier validate` warns about an action on one of them. An
  action may take `r`, `/`, `s` or `S`. The `?` window shows the first line of
  `doc`, or of the procedure's `doc` without one.

A table column is the name of a field, or `{name, show}`, where `show` is one
of:

- `age`: a time, as how long ago it was: `12m`, `3d`, or `in 5d`. Takes RFC 3339
  text or seconds since 1970; without a time zone, a time is taken as UTC.
- `size`: a number of bytes: `1.4 GB`, where 1 GB is 1000 MB.
- `status`: a word in the color of what it means, such as `Running`, `Pending`
  or `failed`. Unknown words have no color.

A value that does not fit is shown unchanged. Sorting uses the value itself, so
`2h` comes before `1d`. The filter finds both the value and what is shown.

`markdown` draws headings, lists, tables, code blocks, `code`, bold and links.
As usual in Markdown, the lines of a paragraph are joined; use `text` to keep
them as they are.

## Procedures

```yaml
- name: restart-unit
  doc: ...
  destructive: true        # confirm dialog; skipped by run-all unless included
  headless_only: false     # true leaves it out of the TUI menu (see below)
  warn_only: false         # downgrade FAIL/ERROR to WARN (environment gap)
  timeout: 60s             # limit for all steps together
  requires: {connections: [...], plugins: [...], env: [...], commands: [...]}
  params: [...]
  steps: [...]
  output: [{widget: log, from: "step-id [| jq]"}]
```

`requires`: what the procedure needs of the machine. If anything is missing, no
step runs and the verdict is SKIP, with all that is missing as the reason. The
same field in `deck.yaml` refuses the whole deck instead. `consolier validate`
does not look, so that CI can check a deck without having its tools;
`consolier doctor` lists all that is missing on this machine.

- `commands`: programs on the `PATH` or in `/usr/local/sbin`, `/usr/sbin` or
  `/sbin`, where `sudo` finds them, or the path of one. They are not run. A
  relative path starts at the folder where consolier was started; the `cwd` and
  `env` of a step do not count.
- `env`: variables that are set and not empty.
- `plugins`: installed ones.
- `connections` (procedures only): names in the deck's `connections`. An unknown
  one is an error of the deck. Whether it answers is not checked.

`headless_only`: for checks meant for CI or cron that would clutter the menu.
The TUI palette still lists them, and `consolier run`, `run --section` and
run-all treat them like any other procedure. consolier 1.0.0-rc.3 and older
reject a deck that uses this field.

`output`: what the TUI shows when the run finishes, one panel per entry.
`widget` is `table`, `keyvalue`, `log`, `text`, `markdown`, `tree` or `gauge`
(0 to 100). The jq half runs on the step's result with secrets already masked.
A `table` shows up to 8 columns; pick them in the jq half if there are more. A
panel with nothing to show says why. If a step failed, the TUI shows that step
first. Headless runs ignore `output`.

Params: `{name, type, required, default, pattern, doc, choices, choices_from}`
with types `string int float bool duration choice multichoice secret path`.
consolier generates the form from them, and masks and redacts `secret`
values.

Steps: exactly one connector call (`exec`/`net`/`http`/`kubernetes`/`sql`/
`grpc`/`plugin`) or a bare `assert`, plus modifiers:

| modifier | meaning |
|---|---|
| `id` | stores the result as `.steps.<id>` for later steps/outputs |
| `transform` | jq over the (successful) call result |
| `when` | jq over the run context; falsy → SKIP |
| `for_each` | jq stream over the context; runs per `item`, collects an array |
| `retry: {attempts, every}` + `until` | poll until the jq over the result is truthy |
| `assert` + `fail` | jq over the context; falsy fails with the templated message |
| `timeout` | limit for the whole step: all attempts, the waits between them, and all `for_each` items together |
| `warn_only` | downgrades FAIL/ERROR of this step to WARN |

The run context every jq/template sees: `{params, steps, profile, env}` plus
`item` (in for_each) and `row` (in view actions). Templates are minijinja:
`{{ params.unit }}`.

jq differs from the usual one in one way: reading a field or the items of a
value that is missing is an error, where the usual jq gives null for the field.
That finds misspelled names. Where a value may really be missing, say so:

| instead of | write |
|---|---|
| `.a.b` | `.a.b? // null`, or another default |
| `.a[]` | `.a[]?` |

A `?` alone gives nothing, not null: `{name, b: .a.b?}` drops the whole object
when `.a` is missing. The jq half of a `from` binding is the exception: there,
an error counts as no data.

Some settings are accepted but have no effect yet: `keymap` and `theme.base` in
`deck.yaml`, a section's `icon`, `capture` and `parallel` of a step, `pty` of
`exec`, and `follow` of a log or of `kubernetes`. The `kubernetes` operation
`watch` always fails. `consolier validate` warns about them.

Verdicts: `OK WARN FAIL SKIP ERROR`; a failed step skips the rest;
`run --section` never aborts and exports Markdown/JSON/JUnit.

## Calls (the connector payloads)

- `exec`: `{cmd: [argv], env, cwd, stdin, sudo}` → `{success, exit_code, stdout, stderr, json, error}` (stdout parsed as JSON when it is; output bytes that are not UTF-8 become `�`). A timeout or cancel also stops the processes the command started, except those running as another user (`sudo`) or whose parent has already exited
- `net`: `{op: tcp|dns|tls|http_ping, target, timeout}` → connected/addresses/days_until_expiry/status
- `http`: `{conn?, method, url, headers, body, timeout}` → `{success, status, json, text}`
- `kubernetes`: `{conn?, op: get|list|logs|exec, api_version, kind, name, namespace, selector, container, cmd}`; `logs` → `{success, stdout}`, the last 500 lines; `exec` → `{success, stdout, stderr, json, status, error}`, and fails if the connection is lost before the command finishes
- `sql`: `{conn, query, params}` → `{success, rows, row_count}`
- `grpc`: `{conn, method: "pkg.Service/Method", message}` → `{success, response}`; `grpc.health.v1.Health/Check` needs no descriptors
- `plugin`: `{plugin, op, connector?, request}` → whatever the plugin returns (see docs/PLUGINS.md)
