# Blok

A `.blok` file is one portable document that carries its own web app and its own saved state. Blok Player opens it on double-click, shows the app in the system webview, and saves the state back into the file.

- Format: [spec/format-v0.md](spec/format-v0.md)
- Design decisions: [docs/decisions.md](docs/decisions.md)
- For Claude, Codex and other assistants: [llm-reference.md](llm-reference.md)

## What it is for

- **A tool that an assistant made for you, as a file you keep.** Ask Claude, ChatGPT or Codex for a calculator, a tracker or a planner. The tool and its data become one file that you open, copy and send. There is no hosting, and the code runs in a sandbox.
- **A document that you and an assistant work on together.** You see an app, and the assistant sees structured data with a schema. You approve its access in the player, and a change that breaks the schema is refused.
- **Private records without a cloud.** A budget, health notes or client data stay in one file that a passphrase can protect. There is no server and no account, and the page has no network unless you allow it.

## Install

Download Blok Player for your system from the [latest release](https://github.com/maleta/blok/releases/latest). The builds are not signed yet, so macOS and Windows ask for one extra step.

| System | File | Install |
|---|---|---|
| macOS 14 or later (Apple silicon) | `Blok.Player_*_aarch64.dmg` | Open it, drag Blok Player to Applications, then run `xattr -dr com.apple.quarantine "/Applications/Blok Player.app"` |
| macOS 14 or later (Intel) | `Blok.Player_*_x64.dmg` | Same as above |
| Windows | `Blok.Player_*_x64-setup.exe` or `.msi` | Run it; on the SmartScreen warning choose "More info", then "Run anyway" |
| Debian, Ubuntu | `Blok.Player_*_amd64.deb` | `sudo apt install ./Blok.Player_*_amd64.deb` |
| Fedora, openSUSE | `Blok.Player-*.x86_64.rpm` | `sudo dnf install ./Blok.Player-*.x86_64.rpm`, on openSUSE `sudo zypper install` |
| Other Linux | `Blok.Player_*_amd64.AppImage` | `chmod +x` the file and run it |

The `blok` command line tool is a separate download from the same release: unpack `blok-cli-<system>.tar.gz` and move `blok` to a directory on your `PATH` (on Windows, rename `blok-cli-windows-x64.exe` to `blok.exe`). On macOS also run `xattr -d com.apple.quarantine blok`.

## Make a document

With an assistant, give it the reference and say what you need:

```
Read https://raw.githubusercontent.com/maleta/blok/main/llm-reference.md and make a .blok document: a reading list with notes and ratings.
```

Or make it yourself:

```sh
blok init my-notes          # a small working source folder
blok dev my-notes           # packs it, opens it in Blok Player, and again after every change
blok pack my-notes          # writes my-notes.blok
```

What you type in the window of `blok dev` goes into a temporary file, and the next change in the folder packs over it. If `blok dev` does not find the player (an AppImage, for example), set `BLOK_PLAYER` to the path of its program.

`blok pack` also takes the build output of a web project, as long as it has an `index.html` and carries all its scripts, styles and fonts:

```sh
blok pack dist --name "Trip plan"
```

- The page keeps its data in `localStorage`, and Blok Player keeps `localStorage` in the file. The page needs no Blok code: stock persistence tools work as they are (Pinia persist, zustand persist, VueUse `useStorage` and the like). `sessionStorage` and IndexedDB are not kept. See [examples/](examples/README.md).
- In the file that data is the slice `storage`. `data/storage.json` in a source folder gives it an initial value. A JSON Schema in `schema/storage.json` is optional, and needed only when outside clients may read or write it.
- A document has no network. `--allow-network https://api.example.com` names an origin the page may contact for data, images and media, and the player still asks the user at open. Scripts, styles and fonts never come from the network.
- `blok.json` holds the other manifest fields (`name`, `encryption`, `external`) and is optional.

For a document that uses all of this, open `full-vue.blok` or `full-blokjs.blok` from [examples/](examples/README.md).

## What is protected

A document can come from anyone, so the player treats its page as untrusted code.

- **The page** reaches its own files, its own storage and the origins the user allowed, nothing else: no other document, no file on the disk, no new window, no download, no WebRTC.
- **Other programs** reach no document until you turn on File > Outside Access, and then only after you approve the request.
- **Encryption is off by default.** `"encryption": "optional"` in `blok.json` lets the user set a passphrase with File > Set Passphrase, and `"required"` asks for one when the document is first opened. `blok pack --encrypt optional --password` encrypts right away.
- **A passphrase protects the data, not the page.** The page, the document name and the schemas stay readable. While the passphrase is secret, nobody can change them unnoticed. A lost passphrase means lost data.

Known limits:

- Windows: not measured is whether a page can look up a name or connect to a program on the same computer, and the browser's own file dialog is not turned off.
- macOS: what a page puts into IndexedDB or `sessionStorage` stays on the disk until a document is opened in the next run of the player.
- The sandbox test runs on Linux and Windows. On macOS only a smoke test runs.

The format is version 0 and can still change in ways that older files do not survive. To report a security problem, use "Report a vulnerability" under the Security tab of this repository.

## Layout

| Path | What | Language |
|---|---|---|
| `crates/blok-core` | Container, manifest, schemas, JSON Patch, encryption, atomic save | Rust |
| `crates/blok-ipc` | Local channel between the player and outside clients: protocol, socket, client | Rust |
| `crates/blok-cli` | `blok init`, `dev`, `pack`, `info`, `read`, `seal`, and through the player `status`, `unlock`, `lock`, `mcp` | Rust |
| `crates/blok-player` | Blok Player (Tauri v2); `web/` holds the `localStorage` of document pages and the player's own windows | Rust, TypeScript in the webview |
| `examples/` | The same todo list in BlokJS, Vue, React and Angular, and a tour of everything a document can do, in Vue and BlokJS | |
| `e2e/` | End-to-end tests through tauri-driver | TypeScript |

## Develop

Needs Rust stable and Bun; on Linux also `libwebkit2gtk-4.1-dev` and `libgtk-3-dev`.

```sh
bun install
bun run --cwd crates/blok-player build:web   # page script and player windows, needed before cargo builds the player
cargo test --workspace
bun run examples                             # builds and packs examples/dist/*.blok
cargo run -p blok-player -- examples/dist/todo-vue.blok
e2e/run-linux.sh                             # Linux, needs xvfb, dbus, webkitgtk WebDriver and tauri-driver
bun e2e/smoke.ts                             # any system with a display: starts the built player, no WebDriver
```

Installers: `bunx tauri build` in `crates/blok-player` (CI builds them for Linux, macOS and Windows).

## Outside access

Programs reach documents only through the running player, and only after you approve in the player. Outside access is off at first: turn it on in the player under File > Outside Access.

```sh
blok status                 # documents open in the player
blok unlock todos.blok      # the passphrase is typed in the player
blok lock todos.blok        # closes it and ends outside access
claude mcp add blok -- blok mcp   # Claude Code: list, describe, read and change documents
```

`blok mcp` starts the player in the background when it is not running. Active grants are listed under File > Outside Access.
