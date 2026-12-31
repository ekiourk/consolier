# Using the TUI

`consolier --deck DIR` opens the deck's home screen. The hint bar at the
bottom of each screen lists the keys that work there. `?` explains them all in
a window, with the signs that screen can show (see [Keys and
signs](#keys-and-signs)). To try it all without a deck of your own, run
`consolier demo`.

## Screens

**Home** shows the menu tree: sections, views (◨), and procedures (▸, or ⚠
when destructive), with a doc panel describing the selection. Procedures
marked `headless_only` are left out; the section heading says how many, and the
palette lists them.

**View** shows live data: a layout of tables, logs, gauges, charts and more,
refreshed on the view's schedule. The first table is focal. Its selected row
feeds `$selected` bindings in sibling widgets and the row-aware actions
listed in the bottom bar.

**Form** collects a procedure's parameters, generated from the spec. Type
into the highlighted field; ←/→ cycles choices, including options fetched
live from the system. Enter runs. Nothing runs while a required field is
empty.

**Run** shows the steps on the left, each with its verdict, what it found (such
as `HTTP 200` or `exit 0`) and how long it took. Output streams in on the
right. When the run finishes, the right side shows the procedure's declared
output, or the step that failed, or why the procedure was skipped. ←/→ goes through the steps: each shows what it
printed, or its result if it printed nothing or only JSON. A result is drawn by
its shape: a list of objects as a table, a flat object as key/value pairs,
anything nested as a tree, where enter folds and unfolds the selected branch.
`r` switches to the raw output and back; a failed step starts with the raw
output. `o` switches between the declared output and everything that was
printed. esc cancels a running procedure.

**Run-all**: `a` on a section runs everything in it sequentially. It never
aborts on failure and skips destructive procedures. Below each procedure that
did not end OK is the reason. `e` exports the report.

## Global keys

| key | action |
|-----|--------|
| `ctrl+p` or `/` (home) | fuzzy palette: jump to any view or procedure |
| `a` (home) | run every procedure of the selected section |
| `?` or `F1` | the keys and signs of this screen; again for this manual. In forms and filters `?` is typed, so use `F1` |
| `F12` | log drawer (see below) |
| `esc` | back / cancel / release focus |
| `q` | quit (home) / back elsewhere |
| `ctrl+c` | quit from anywhere, cancelling any run |

Views add: `jk` to move, an action key on the selected row, `/` to
filter, `s`/`S` to sort by column and direction, `r` to refresh.

Runs add: `←→` (or `h`/`l`) to select a step, `r` for its formatted or raw
result, enter to fold a branch of a tree, `o` for the declared output or everything printed, `jk` to scroll,
`g`/`G` for the top or the end, and tab to move between several output panels.

## Keys and signs

`?` opens a window over the current screen. It lists every key that works there,
with the actions of a view and what they do, and explains the signs and results
that such a screen can show:

| sign | meaning |
|------|---------|
| `◨` | a view |
| `▸` | a procedure in the menu; elsewhere a folded branch |
| `▾` | an open branch |
| `⚠` | a procedure that can destroy something; in a view, data that could not be fetched |
| `⟳` | running, or fetching data |
| `↕` | the column that sorts the rows, with `↑` or `↓` for the direction |
| `✗` | what keeps a form from running |
| `▌` | where the text you type goes |
| `•••` | a secret |
| `…` | more than fits, or not finished |

| result | meaning |
|--------|---------|
| `OK` | as expected |
| `WARN` | not as expected, but the deck says it is only a warning |
| `FAIL` | checked, and not as expected |
| `ERROR` | it could not run or be checked, or it was cancelled |
| `SKIP` | it did not run |

What runs or refreshes goes on while the window is open. `esc` closes it.

## Links

Addresses that start with `http://` or `https://` are underlined and can be
opened, in most terminals with ctrl+click. An address that is cut or wrapped
opens in full, and so does the text of a Markdown link. One that contains a
masked secret is not a link, because it would lead to the wrong place, and
neither is one that stops at an unusual character, such as `{` or `\u0026`.
Terminals that do not support links show the text only.

## The log drawer (F12)

The drawer shows everything the app does, down to DEBUG, always: connector
calls with timings, run verdicts, plugin chatter.

- `F12` opens it focused (accent border): `jk` scrolls, `l` cycles the
  minimum level, `G` resumes following, `q` closes.
- `esc` releases focus (dim border): the drawer stays open, tailing, while
  the screen underneath takes every key again. `F12` refocuses.

The log file (`consolier doctor` shows where) persists across sessions.
`$CONSOLIER_LOG` filters the file only, never the drawer.

## Forms in one breath

Type to edit, `↑↓`/tab between fields, ←/→ toggles booleans and cycles
choices, enter runs, esc backs out. Destructive procedures ask once more, and so
do the actions of a view that are marked `confirm`.

## When something looks wrong

A red panel where data should be is the data source's own error, and it
names the command or endpoint that failed. An empty pane with a normal
border means the call succeeded and there is simply nothing to show. F12 has
the full story.

If a deck does not open, or its procedures are skipped, `consolier doctor --deck
DIR` lists all that they need and this machine does not have.
