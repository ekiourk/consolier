# Changelog

## 0.9.0 (2026-12-31)

This is newer than 1.0.0-rc.6, although its number is lower. The release
candidates promised a 1.0 too early: decks may still have to change. Until 1.0,
a version such as 0.9.1 only fixes, and one such as 0.10.0 may change how decks
work and says so here.

Changes since 1.0.0-rc.6.

### Before you upgrade

- **`confirm: true` on a view's action asks before its procedure runs.** It was
  ignored: only a `destructive` procedure asked, and it still always does.
- **Only `y` answers yes to that question.** Enter did too, although the question
  says that any other key cancels, so a second enter in a form could run it.

### New

- **A deck for a website behind Cloudflare**: `consolier deck new edge --template
  cloudflare`. It shows the traffic, the errors and the DNS records, and has a key
  that clears the cache after asking. It uses Cloudflare's `cf` command and your login.
- **`consolier validate` warns about settings that have no effect yet**:
  `keymap`, `theme.base`, `icon`, `capture`, `parallel`, `pty`, `follow`, and the
  `kubernetes` operation `watch`. Decks with them still open and run.
- **`consolier doctor` lists what this machine misses** of what the deck and its
  procedures require, so that you can install it all at once.

### Fixed

- **A command that fails says why.** The error of `exec` has the last line that
  the command wrote to its error output, not only its exit code. In a view, that
  was all there was to see.
- **`ctrl+p` cancels an open question.** It stayed open under the palette, and a
  later key could answer it.

### Known problem

The tests sometimes stop without an error on the macOS machines of our CI. We
have not found the cause. It has not been seen outside CI, but we have no Mac
to try it on. If consolier hangs on yours, please open an issue.

## 1.0.0-rc.6 (2026-12-30)

Changes since 1.0.0-rc.5.

### Before you upgrade

- **`requires` is checked.** Only the plugins of a deck were; its `commands` and
  `env`, and all that a procedure requires, were ignored. Now a deck that misses
  something does not open or run, and says what it needs.
- **A procedure that misses something is skipped**, with the reason, and
  `consolier run` ends with exit code 3. It used to run and fail with 1 or 2, or
  end with 0 if it is `warn_only`, such as `smart-summary` in the `linux-host`
  deck.

### New

- **Running a whole section says why a procedure did not end OK**, in the
  terminal interface and with `consolier run --section`.
- **`consolier validate` warns about actions that never run**, as their key is
  `j`, `k`, `q` or `?`, is not a single character, or belongs to an earlier
  action of the same view.
- **The `?` window shows the `doc` of a view's action**, if it has one, instead
  of its procedure's. It used to be shown nowhere.

### Fixed

- **The message of a `for_each` step is from the item that gave the verdict.** It
  was from the first item that failed, even if a later one was worse.

### Known problem

The tests sometimes stop without an error on the macOS machines of our CI. We
have not found the cause. It has not been seen outside CI, but we have no Mac
to try it on. If consolier hangs on yours, please open an issue.

## 1.0.0-rc.5 (2026-12-30)

Changes since 1.0.0-rc.4.

### Before you upgrade

- **`?` shows the keys of the current screen in a window**, with the actions of
  a view and what the signs and results of that screen mean. Press it again for
  the manual, which it used to open. `F1` does the same, also in forms and
  filters, where `?` is typed as text.
- **`R` restarts a unit in the `linux-host` deck.** It was `r`, which refreshes
  in every other view. Decks you already made from it do not change.

### New

- **Web addresses on the screen are links.** They are underlined, and most
  terminals open them with ctrl+click, also where an address is cut or wrapped.
- **`[text](url)` in Markdown is a link** if it is a web address. The address
  used to be dropped.

### Fixed

- **`?` can be typed in the palette.** It used to open the manual.
- **`ctrl+c` quits while the log drawer has the keys**, as everywhere else.
- **`s` reaches every column of a table inside a tab.** It used to stay on the
  first.
- **Branches of a `tree` in a view have the sign of an open branch**, `▾`, as in
  the result of a run.
- **Tabs are shown as spaces.** They used to be left out, which joined the words
  around them.
- **The bar at the bottom of a view leaves out `r refresh`**, `/ filter` or
  `s/S sort` if the view uses that key for an action of its own.

### Known problem

The tests sometimes stop without an error on the macOS machines of our CI. We
have not found the cause. It has not been seen outside CI, but we have no Mac
to try it on. If consolier hangs on yours, please open an issue.

## 1.0.0-rc.4 (2026-12-30)

Changes since 1.0.0-rc.3.

### Before you upgrade

- **View sources are fetched at the same time**, up to 8 at once, so a view is
  ready much sooner and sources that hang no longer add up. `plugin` sources
  are still fetched one after another. If a source relied on an earlier one
  having run first, combine the two into one command.
- **The `markdown` widget draws Markdown**: headings, lists, tables, code, bold
  and links. It used to show the plain text. The lines of a paragraph are now
  joined; use `text` to keep them as they are.
- **Sorting a column that mixes numbers and text has a clear order**: numbers
  first, then text, and empty cells after the numbers.

A deck that uses `show` in table columns or `headless_only` is rejected by
version 1.0.0-rc.3 and older.

### New

- **`consolier demo` opens a tour with made-up data**: every widget, input type
  and outcome. It changes nothing and needs no network. `consolier deck new
  NAME --template demo` makes a copy to edit.
- **A deck for a service in Kubernetes**: `consolier deck new NAME --template
  kubernetes`. It shows the health of the service's pods and deployments, and
  has actions for logs and for a restart that waits until the new pods are
  ready.
- **A deck that tells a story**: `decks/orders` has a service with a problem to
  find and fix, with made-up data. The README explains it.
- **Table columns can show ages, sizes and colored status**, with
  `{name: created, show: age}` in a view's `columns`. Sorting uses the real
  value. Plain column names work as before.
- **The run screen shows a procedure's declared `output`** as tables, logs and
  other panels when the run finishes. It used to be ignored, so `http`, `net`
  and other steps that print nothing left the pane empty.
- **Each step can be looked at on its own** with ←/→: what it printed, or its
  result. A result is drawn by its shape, such as a table for SQL rows or a
  list in an HTTP response, and so is JSON printed by a command. `r` shows the
  raw output, with JSON in color. Branches of a tree can be folded with enter.
  The step list also says what each step found and how long it took, such as
  `HTTP 200 · 2ms`.
- **`headless_only: true` leaves a procedure out of the TUI menu.** It is for
  checks meant for CI or cron. The palette still lists it, and every kind of
  run includes it. Version 1.0.0-rc.3 and older reject decks that use it.
- **Linux builds of every pull request and of `master`** can be downloaded from
  their CI run, to try a change before it is released. They are not signed, and
  `--version` shows the commit.
- `validate` warns about an `output` widget that cannot be shown there, such as
  `chart`.

### Better

- **Table columns are as wide as their content needs**, so a long name is no
  longer cut while a short column has space to spare. A cell that is still cut
  ends in `…`.
- **Large tables with a `highlight` are much faster**: its condition was
  compiled again for every row each time the screen was drawn.
- **jq says when a value is missing**, and what to write where that may happen.
  It used to say `cannot use null as iterable (array or object)`.
- **Kubernetes errors say what went wrong**, such as `Connection refused`. They
  used to stop at `client error (Connect)`. A refusal by the server, such as
  `pods "web" not found`, is no longer shown twice.
- **The palette scrolls.** It used to show only the first 12 matches, and
  moving further down selected entries that were not visible.
- **Selected lines can be read in a light terminal.** They had a fixed dark
  background; now the terminal's own text and background colors are swapped.
- **The help screen (`?`) wraps its text** to the width of the terminal. In a
  narrow one, the ends of long lines could not be read.
- **A chart no longer goes below zero** when none of its values do. It used to
  show a scale from `-240`, for example, for a count that dropped to 6.

### Known problem

The tests sometimes stop without an error on the macOS machines of our CI. We
have not found the cause. It has not been seen outside CI, but we have no Mac
to try it on. If consolier hangs on yours, please open an issue.

## 1.0.0-rc.3 (2026-12-29)

Changes since 1.0.0-rc.1. Version 1.0.0-rc.2 was never published.

### Before you upgrade

**Everyone**

- **A step's `timeout` now covers the whole step:** all attempts, the waits
  between them, and all `for_each` items together. It used to restart for each
  attempt and item. A step with `timeout: 10s` over 20 items had 10 seconds for
  each and now has 10 seconds in total, so some decks need a longer `timeout`.
  A procedure's `timeout` now holds across all of this too.
- **View sources and `choices_from` are stopped after 30 seconds.** This was the
  intended limit, but only `http` and `net` calls kept to it, so a command that
  hung kept a view or form waiting. If a source needs longer, set the new
  `timeout` on it: `{timeout: 2m, exec: {…}}`.
- **A timeout or cancel also stops what a command started.** A step can no
  longer leave a background process running that way. The exceptions are
  processes running as another user (`sudo`) and those whose parent has already
  exited.
- **Kubernetes `exec` fails when the connection is lost** before the command
  finishes. It used to be reported as a success.
- **`secret` defaults must be quoted strings.** Unquoted numbers and booleans
  fail validation: write `default: "1234"`.
- **Durations cannot have a space inside a number.** `1 0s` used to be read as
  10 seconds and now fails validation.
- **Building from source needs Rust 1.88.** That was already the case, but the
  project said 1.85.

**If you use plugins**

- **`plugin approve` now asks before it approves.** Scripts need `--yes`.
- **Plugins must start within 10 seconds**, including the answer to `describe`.
  Do slow setup on the first `execute` instead.

**If you run a plugin registry**

- **Sign each `manifest.json`**, and sign it again whenever it changes. Until
  you do, `plugin install` and `plugin update` fail for everyone who uses a
  key. See [the registry section of PLUGINS.md](docs/PLUGINS.md#the-registry).

### Security

- Secrets could appear in assert messages, `choices_from` errors, plugin logs
  and the parameters shown on the run screen. They are now masked there.
- Secrets that span several lines, contain characters that JSON escapes, or
  consist only of digits are now masked too.
- A rejected `secret` value is no longer repeated in the error message.
- `plugin approve` used to approve without asking. It also shows control
  characters escaped now, so a plugin cannot hide what it asks for.
- A plugin's name and version are now covered by a signature. A registry could
  pass off an old or different signed plugin as a new version.
- The installer stops when the checksum is missing, or when `minisign` is
  installed and the signature is missing. It used to carry on in both cases.
  Without `minisign` it now warns that the signature was not checked.
- Dependencies are updated to versions without known vulnerabilities, with two
  exceptions explained in `deny.toml`.

### Fixed

**Commands and plugins**

- Output that is not valid UTF-8 no longer cuts off the rest, hangs the run or
  fails the call. Such bytes show as `�`. This applies to `exec`, plugins, and
  Kubernetes `exec` and `logs`.
- `exec` no longer hangs when given a large `stdin`.
- A plugin that crashes during a call fails the step at once instead of hanging
  the run. The next call starts it again.
- Kubernetes `exec` no longer hangs when a command writes a lot to stderr, and
  says why a command failed.
- `ca_bundle` and `descriptor_set` accept an absolute path from `${env:…}`,
  `${file:…}` or `${cmd:…}`.
- Masking a secret can no longer change the outcome of an assert, or be
  submitted by a form in place of the real value.

**Terminal UI**

- A cancelled run no longer marks the next one as finished or makes it
  impossible to cancel.
- With two runs open, both can be cancelled.
- A run that ends while Help is open shows its result.
- Searching the palette no longer crashes on names with letters such as `ö`.

**Reports**

- `run --md` no longer crashes when it shortens output that contains multi-byte
  characters.
- JUnit files stay valid when a message contains control characters, such as
  terminal colour codes.
- Messages with several lines stay inside their Markdown table row.

**Installer**

- Works on systems that have `shasum` but not `sha256sum`.
