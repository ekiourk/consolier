# Writing consolier plugins

A plugin is an executable named `consolier-plugin-<name>` that speaks a
newline-delimited JSON protocol on stdio. Any language works. Rust authors get
it for free from `consolier-plugin-sdk`; everyone else implements the protocol
below directly (it is ~40 lines of Python).

## Where plugins live

Search order: `~/.local/share/consolier/plugins/<name>/current/consolier-plugin-<name>`
(managed by `consolier plugin install`), then `$PATH`.

A deck declares what it needs; consolier refuses to run without it:

```yaml
requires: {plugins: [echo]}
```

A step or view source calls it:

```yaml
- id: say
  plugin: {plugin: echo, op: say, request: {greeting: "hi"}}
```

Before the first use on a machine, the operator reviews the plugin's declared
permissions and confirms: `consolier plugin approve <name>` prompts
`[y/N]` (anything but `y`/`yes`, including EOF, refuses); pass `--yes`
to skip the prompt in automation. Control characters in the manifest are
shown escaped.

Reading the permissions means running the plugin, so its code executes
before you answer the prompt. Approve only plugins you already trust enough
to run.

## The protocol (v1)

Line-delimited JSON. The plugin speaks first. stderr is for logs only.

```text
plugin → {"protocol":"consolier-plugin","protocol_version":1,"features":[]}
host   → {"protocol":"consolier-plugin","protocol_version":1,"features":[]}
host   → {"id":1,"method":"describe","params":null}
plugin → {"id":1,"result":{"name":"echo","version":"0.1.0","protocol_version":1,
          "connectors":[{"name":"echo","ops":["say"]}],
          "permissions":{"network":[],"fs":[],"exec":false,"connectors":[]}}}
host   → {"id":2,"method":"execute","params":{"connector":null,"op":"say","request":{"x":1}}}
plugin → {"id":2,"stream":{"line":"working…"}}          (zero or more)
plugin → {"id":2,"result":{"success":true,"echoed":{"x":1}}}
```

Rules:
- The host loads plugins with an OLDER or equal `protocol_version`, never newer.
- Every request gets exactly one `result` or `error` line, after any `stream` lines.
- `{"method":"cancel","params":{"id":N}}` (no id) asks to stop request N; still answer it.
- `{"method":"shutdown"}` means exit.
- A plugin has 10 seconds from its start to send its first line and answer
  `describe`. Do slow setup on the first `execute` instead.
- If a plugin exits or closes its stdout, every unanswered request fails. The
  next call starts a new process, so keep nothing in memory that must survive.
- Result values should carry `success: bool`: the runner fails the step when it is false.

## A complete Python plugin

```python
#!/usr/bin/env python3
# consolier-plugin-hostname — the whole plugin.
import json, socket, sys

MANIFEST = {
    "name": "hostname", "version": "0.1.0", "protocol_version": 1,
    "connectors": [{"name": "hostname", "ops": ["get"]}],
    "permissions": {"network": [], "fs": [], "exec": False, "connectors": []},
}

def send(msg):
    print(json.dumps(msg), flush=True)

send({"protocol": "consolier-plugin", "protocol_version": 1, "features": []})
sys.stdin.readline()  # host hello

for line in sys.stdin:
    msg = json.loads(line)
    mid, method = msg.get("id"), msg.get("method")
    if method == "shutdown":
        break
    if mid is None:
        continue  # notifications (cancel) — v1 ignores
    if method == "describe":
        send({"id": mid, "result": MANIFEST})
    elif method == "execute":
        send({"id": mid, "result": {"success": True, "hostname": socket.gethostname()}})
    else:
        send({"id": mid, "error": f"unknown method {method}"})
```

`chmod +x` it, put it on `$PATH`, `consolier plugin approve hostname`, done.

## The registry

A registry is a static tree: a directory or an http(s) prefix. Mirroring for
an air gap is `consolier plugin mirror <dir>` plus pointing
`$CONSOLIER_PLUGIN_REPOSITORY` at the copy.

```text
index.json                              {"registry_version":1,"plugins":["echo"]}
plugins/echo/manifest.json              see below
plugins/echo/manifest.json.minisig
plugins/echo/0.1.0/x86_64-linux/consolier-plugin-echo
plugins/echo/0.1.0/x86_64-linux/consolier-plugin-echo.minisig
```

```json
{
  "name": "echo", "tier": "community", "latest": "0.1.0",
  "versions": {
    "0.1.0": {
      "targets": {
        "x86_64-linux": {"url": "plugins/echo/0.1.0/x86_64-linux/consolier-plugin-echo",
                          "sha256": "…"}
      }
    }
  }
}
```

Verification on install and update: sha256 always, and minisign signatures
against a key given via `--pubkey` / `$CONSOLIER_PLUGIN_PUBKEY`. Two files need
one, each in a `.minisig` file next to it:

- the program, which shows that it comes from the key's owner
- `manifest.json`, which ties each program to its plugin name and version, so
  a registry cannot pass off an old or different signed program as this one

Sign both in CI with the standard `minisign` tool, and sign the manifest again
every time it changes:

```sh
minisign -S -s minisign.key -m plugins/echo/manifest.json
```

A registry can still offer an old manifest together with its old signature.
`plugin update` does not go back to an older version because of that, as long as
versions look like `1.2.3`, but `plugin install` would install the older one.

`--allow-unsigned` allows installing without a key (the DuckDB model). Only
sha256 is checked then, so you are trusting the registry completely. If a key
is given as well, signatures are still required.
