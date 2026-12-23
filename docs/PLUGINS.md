# Plugins

FreeBV plugins are WebAssembly components. They run in a sandbox that
starts with no access at all: no files, no network, no clock, no other
plugins. Everything a plugin can do is a host call, and every host call
checks a permission the user granted. Native plugins (`.dll`, `.so`,
scripts) are not supported and never will be.

> Status: API `0.1`, unstable until FreeBV 1.0. Signed packages, registries
> and developer-mode folders work in the app; server plugins follow.

## Try one

1. `sh scripts/build-plugins.sh` (or build a plugin yourself, below).
2. In FreeBV: **File > Plugins…**, tick **Developer mode** (a red banner
   stays up while it is on).
3. **Load plugin folder…** and pick the folder with `plugin.toml`. FreeBV
   looks for the `.wasm` next to it or under
   `target/wasm32-unknown-unknown/release/`.
4. Check the permissions on the install screen and click **Install**.

Viewer plugins' panels appear under **View**, their commands under
**File > Plugin commands**. Format plugins' formats are tried after the
built-in ones when you open a file. **Reload** in the Plugins window picks
up a rebuilt `.wasm`; unticking a permission applies at once.

Plugins may use any licence; see
[LICENSE-PLUGIN-EXCEPTION](../LICENSE-PLUGIN-EXCEPTION). The interface
files in [`wit/`](../wit) and the examples in [`plugins/`](../plugins) are
MIT OR Apache-2.0, so you can copy them freely.

## Kinds

| Kind | WIT world | What it does |
|---|---|---|
| `viewer` | `freebv:plugin/viewer` | Panels, commands, overlays and analysis in the app |
| `format` | `freebv:plugin/format` | Reads a board file format: bytes in, board out, nothing else |
| `server` | `freebv:plugin/server` | Hooks inside FreeBV_SRV (see [Server plugins](#server-plugins)) |

## Write one

Plugins are written in Rust with [`wit-bindgen`](https://crates.io/crates/wit-bindgen)
and built for `wasm32-unknown-unknown`. The quickest start is a new project
from the template:

```sh
rustup target add wasm32-unknown-unknown          # once
freebv plugin new board-stats                     # makes ./board-stats
cd board-stats
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/board_stats.wasm .
```

Then in FreeBV open **File > Plugins…**, tick **Developer mode** and choose
**Load plugin folder…** with that folder. The template
([`plugins/template`](../plugins/template)) adds one panel that counts the
board's parts, pins and nets; edit `src/lib.rs` and `plugin.toml` from
there. Bigger examples: [`plugins/examples/hello`](../plugins/examples/hello)
(panel, command, overlay, storage), [`plugins/examples/pinlist`](../plugins/examples/pinlist)
(a format plugin) and [`plugins/examples/upload-guard`](../plugins/examples/upload-guard)
(a server plugin).

The `.wasm` that comes out is a core module carrying its interface; FreeBV
turns it into a component when it loads it, so no other tools are needed.
When it works, [sign and publish](#sign-and-publish) it.

## plugin.toml

```toml
id = "hello"                 # 2-64 lower-case letters, digits, -
name = "Hello board"
version = "0.1.0"            # semver
publisher = "Your name"
licence = "MIT"              # any licence
source = "https://github.com/you/hello"   # optional; required for the official registry
description = "What it does, in a sentence or two."
kind = "viewer"              # viewer | format
api = "0.1"                  # plugin API version
wasm = "hello.wasm"
permissions = ["board.read", "ui.panel"]

# Format plugins only:
[[formats]]
id = "pinlist"
name = "FreeBV pin list"
extensions = ["pinlist"]     # hints only; files are detected by content
sniff_order = 1000           # >= 100; built-in formats are asked first
```

Unknown keys and unknown permissions are errors, not warnings.

## Permissions

| Permission | The user sees | Risk |
|---|---|---|
| `board.read` | Read the board that is open | Low |
| `board.annotate` | Add highlights, labels and marks over the board | Low |
| `view.navigate` | Select and show parts, nets and pins | Low |
| `ui.panel` | Add a panel | Low |
| `ui.command` | Add menu commands | Low |
| `notes.read` | Read your notes on the open board | Medium |
| `notes.write` | Add notes to the open board | Medium |
| `file.plugin-dir` | Keep its own data (8 MiB key-value store) | Low |
| `clipboard.write` | Copy text to the clipboard | Low |
| `net:<host>` | Connect to `<host>` over the internet (https only, exact host) | High |
| `format.parse` | Open a board file format (format plugins; nothing else allowed) | Low |
| `server.kv` | Keep its own data on the server (server plugins) | Low |
| `upload.read` | Check uploaded files: size, visibility, the uploader's role, first 1 MiB | Medium |
| `submission.read` | See submissions waiting for review (name, submitter, counts) | Medium |
| `search.read` | See the text of files being indexed, add search words | Medium |
| `ai.reward` | Decide how many AI credits approved submissions earn | Medium |
| `ai.read` | Read what members ask the server's AI, and refuse questions | High |
| `file.open-picker`, `server.call`, `format.export` | Reserved for later | |

A call without its permission returns an error naming the permission, for
example `permission board.read not granted`; it never prompts. The user can
take any permission away at any time, and that applies on the next call.
No permission reaches the FZ key, server logins, file paths, other
plugins' data, processes or native code.

## Limits

Each call runs with a memory cap, an instruction budget and a wall-clock
timeout:

| Call | Memory | Time |
|---|---|---|
| panel, overlay, events | 64 MiB | 2 s |
| commands, panel input | 64 MiB | 30 s (network time included) |
| format sniff | 64 MiB | 0.5 s, first 64 KiB of the file |
| format parse | 512 MiB | 20 s |
| server hook | 64 MiB | 2 s |

A plugin that traps, panics or runs over a limit is restarted from a fresh
instance (its in-memory state is lost); after three faults it is turned
off until FreeBV loads it again. Plugin UI is drawn by FreeBV from
declarative widgets inside a frame that names the plugin; a plugin cannot
open windows or dialogs, and its overlay colours are theme roles, not RGB.

## Server plugins

A `server` plugin runs inside FreeBV_SRV in the same host, with no WASI
and no network. It exports `hooks()`, naming the hooks it implements, and
the server calls each hook with one item in a fresh instance:

| Hook | Needs | Gets | Returns |
|---|---|---|---|
| `upload.validate` | `upload.read` | hash, size, visibility, uploader's role, first 1 MiB | accept, or reject with a reason |
| `submission.review` | `submission.read` | id, name, submitter, file and record counts | a verdict and a note for moderators |
| `search.index` | `search.read` | hash, format, extracted names | extra search words (up to 1000) |
| `ai.reward` | `ai.reward` | id, name, submitter, counts of files, notes and reading sets, length of the notes, credits so far | credits to give instead, and why |
| `ai.request.filter` | `ai.read` | member, role, model, the conversation's text | allow, or refuse with a reason |

Anything it keeps goes in its own key-value store on that server
(`server.kv`; keys up to 256 bytes, values up to 1 MiB). It never sees the
database, the blob store, accounts, tokens or other plugins. Server
plugins may only hold server permissions, and app plugins may not hold
them. `plugins/examples/upload-guard` is a small example.

The two `ai.` hooks are for servers that share AI help. Build for the
`server-ai-plugin` world instead of `server` to have them; a plugin that
lists one without being built for it does not load.
`plugins/examples/ai-rules` shows both.

- `ai.reward` runs when a submission is approved. It starts from the
  admin's reward table, and the server's monthly cap applies to whatever it
  answers. If it fails, the table's amount stands. It can run again for the
  same submission.
- `ai.request.filter` runs on every request to the AI, before anything is
  sent or charged, including the ones that carry tool results. If it fails,
  the request is refused. It gets text only, never photos or the server's AI
  key, and it can't change the request. Members see the names of plugins
  that read their questions.

## Sign and publish

Every plugin outside developer mode is a signed `.fbvp` package: a
tar + zstd archive with `plugin.toml` (carrying the component's
`sha256`), the component, `plugin.sig` (a minisign Ed25519 signature of
`plugin.toml`) and `plugin.pub` (your public key).

```sh
freebv plugin keygen ~/.freebv-keys          # once; keep plugin.key private
cargo build --release --target wasm32-unknown-unknown
freebv plugin pack . ~/.freebv-keys/plugin.key   # writes <id>-<version>.fbvp, prints its sha256
```

FreeBV pins your key on first install, like SSH. A later version signed
by another key is refused, and so is an older version than the one
installed. Users can install a `.fbvp` with **Install from file…**; the
install screen shows your key id so they can check it with you.

### Registries

A registry is a git repository with an `index.json`, read over HTTPS
(the official one is `MMorokk/FreeBV-plugins`). Users can add others in
the Plugins window. Each entry pins the publisher key and each version's
package hash:

```json
{ "registry": 1, "name": "FreeBV plugins",
  "plugins": [ { "id": "hello", "name": "Hello board", "publisher": "You",
    "key": "<contents of plugin.pub>", "source": "https://github.com/you/hello",
    "description": "...", "kind": "viewer",
    "versions": [ { "version": "0.1.0", "api": "0.1",
      "url": "https://github.com/you/hello/releases/download/v0.1.0/hello-0.1.0.fbvp",
      "sha256": "<printed by freebv plugin pack>",
      "permissions": ["board.read", "ui.panel"], "revoked": null } ] } ] }
```

A download must match the listed hash, id, version and key. Updates are
never silent: a version asking for nothing new is one click (or
automatic, if the user ticks **Update on its own**); one asking for more
shows the install screen again. Setting `revoked` to a reason turns that
version off for everyone on their next refresh. Entries that fail a
check are left out with a note; they never hide the rest of the index.

To publish in the official list, open a pull request in
[MMorokk/FreeBV-plugins](https://github.com/MMorokk/FreeBV-plugins) that
adds your entry. Its CI runs `freebv-registry-check` (in this repository's
`freebv-plugin-host`) on every listed package: the hash, the signature by
the listed key, id, version, kind, API and permissions must match, the
plugin must load, and the source must be public. Run it yourself first:

```sh
cargo install --locked --git https://github.com/MMorokk/FreeBV freebv-plugin-host --bin freebv-registry-check
mkdir packages && cp hello-0.1.0.fbvp packages/<sha256>.fbvp
freebv-registry-check index.json packages --official
```

## Testing the host

```sh
sh scripts/build-plugins.sh            # builds plugins/ into target/plugins
cargo test -p freebv-plugin-host
```

`plugins/tests/` holds plugins that misbehave on purpose (endless loops,
memory and stack exhaustion, panics, undeclared permissions, network to
other hosts, bad boards); the host tests check each is contained. Set
`FREEBV_REQUIRE_PLUGINS=1` to make the tests fail, not skip, when the
plugins are not built (CI does).
