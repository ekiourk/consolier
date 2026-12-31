# Philosophy

consolier is opinionated. Knowing the opinions makes the tool predictable.

## The spec is the product

A deck, a directory of YAML, is the interface. Menus, views, forms, checks:
all generated from it. Every screen comes either from the spec or from the
tool's own machinery. (The spec behind any running TUI is always inspectable
from inside it. Finding out how is left as a small pleasure.)

## Decks are configuration, not code

The spec's control flow stops at `when` and `for_each`, deliberately. When a
deck cannot express something, the answer is a script, a service endpoint, or
a plugin, never a cleverer deck. This keeps decks readable by the person on
call at 2am, which is the whole point.

## Verdicts are honest

Every procedure ends in exactly one of `OK WARN FAIL SKIP ERROR`.
A missing tool must not read as a broken system: a procedure that `requires` it
is skipped, and `SKIP` always carries its reason. `warn_only` says that a check
matters less: what would be FAIL or ERROR is WARN. Exit codes follow the same
contract headless (0 OK/WARN, 1 FAIL, 2 ERROR, 3 if everything was skipped), so a
deck doubles as a CI check without translation.

## Destructive is explicit

A procedure marked `destructive` gets a warning glyph in menus and a confirm
dialog before running, and run-all skips it unless explicitly included. An action
of a view can ask the same question for any other procedure, with `confirm`.
Nothing else may mutate the systems a deck operates on.

## Degrade, don't die

A failed data source renders its own error where the data would be. Data
that is merely absent renders as empty, and live-fetched form options fall
back to free text when the fetch fails. An operations console must be at its
best exactly when the systems around it are at their worst.

## Everything visible can explain itself

Every menu entry and form field shows its `doc:`. When a deck omits one, the
tool shows what it knows instead (type, default, pattern) and `validate`
warns the deck author. The tool treats unexplained UI as a defect of the
deck.

## The terminal is sacred

While the TUI runs, nothing writes to stdout or stderr, plugins included.
Logs flow to the F12 drawer and the log file. A corrupted screen is a broken
tool.

## Modal versus companion

Overlays that capture a decision (the palette, confirm dialogs) take the
whole keyboard for as long as they are open, which is never long. Panes that
accompany work (the log drawer) keep "visible" and "focused" as separate
states: they can stay open, tailing along, while the screen underneath keeps
every key. The border always shows which pane has focus.

## Secrets never echo

`${env:}` / `${file:}` / `${cmd:}` references and `secret`-typed params are
resolved once at load and redacted from every output, result, report, and
log.

## One deck, every mode

The same deck drives the interactive TUI, headless runs, JUnit reports for
CI, and scheduled checks. If it works on your laptop it works as a cron job.
