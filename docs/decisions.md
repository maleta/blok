# Decisions

## Stack

| # | Decision | Why |
|---|---|---|
| 1 | Tauri v2 instead of Electrobun. | Spike, verified in Electrobun 2.0.2 source: no file associations on Linux or Windows (the open-file handler is a stub, argv is never forwarded), macOS arm64 only, no save dialog, no single instance. |
| 2 | Everything outside the webview is Rust: `blok-core`, `blok` CLI, player backend. TypeScript only for code that runs inside a page. | One implementation of the format; ~3.8 MB `.deb` instead of ~30 MB with a Bun sidecar. |
| 3 | Linux, macOS and Windows from the start; a version tag builds and tests all three (row 63). | A document has to open wherever it is sent. |
| 4 | Monorepo: Cargo workspace (`crates/`) + Bun workspaces (`examples/`, `e2e/`, the player's web code). |  |

## Document page

| # | Decision | Why |
|---|---|---|
| 5 | The page has one API, and it is not Blok's: `window.localStorage`, which the runtime keeps in the file (rows 58 to 61). There is no client library, no load or save call and no save command. | A page written for a browser is a document as it is. One path, and no Blok code for the author to learn or keep current. |
| 8 | Player windows (start, passphrase prompt) in plain TypeScript, no framework. | Small enough. |
| 64 | An entry page named `index.html` opens at the address of its folder, `/` by default, not at `/index.html`. | Vue Router and React Router with history routes found no route for `/index.html` and showed an empty page (measured). |

## Sandbox

| # | Decision | Why |
|---|---|---|
| 12 | Each open document gets its own origin `blok://<random>.localhost` (`http://blok.<random>.localhost` on Windows), new on every open. | Isolates documents from each other; `localStorage` never outlives the session, so state stays in the file. |
| 13 | No `incognito` webviews. On Linux and Windows every run of the player has its own browser profile folder, removed when the player exits and, after a kill, when the next one starts. On Linux it sits in `XDG_RUNTIME_DIR` when that is the user's own closed directory, so it stays in memory (swap aside); otherwise, and on Windows, under the player's local data folder. macOS has no profile folder: windows share the default data store, which is emptied once per run, at the first document. | Measured before: a page copied a slice of an encrypted document to `localStorage`, and it stayed readable on disk after the player exited. Incognito on WebKitGTK breaks the `blok://` protocol in every window after the first (found in testing). Cost of memory on Linux: a page can fill the runtime directory up to the engine's storage quota. |
| 14 | Document CSP: own origin only, inline scripts and styles allowed, no `eval`, no frames, no forms to elsewhere. Navigation away, new windows and downloads are refused. | Inline `<script>` is common in documents; blocking network is what stops exfiltration. Consequence: Vue's in-HTML template compiler does not work, precompiled SFCs do. |
| 15 | Document windows may call only `blok_storage_write` (Tauri capabilities); player windows only their own commands. | Verified by the e2e probe: every other command is refused. |
| 16 | Passphrases are typed only into a trusted player window, never into a document page. | A document could fake a prompt. |
| 17 | `permissions.network` origins are confirmed in a dialog at open, for that session only. | No "forever" grants by default. |
| 50 | Every window sends its requests to a proxy. For most windows the proxy does not exist (`socks5://127.0.0.1:1`). A document the user allowed network for gets a proxy inside the player that tunnels to its allowed origins and refuses everything else, and a browser profile of its own for that session. | Measured: with the CSP alone, `<link rel="preconnect">` still resolved an outside name. The proxy setting belongs to the profile, so windows that share one must agree. The player's proxy connects directly, so a network-allowed document does not work where the system needs a proxy of its own to reach the internet. |
| 51 | WebRTC is turned off in the engine: a WebKitGTK setting on Linux, a WebKit switch outside the public interface on macOS (used only when the system has it), and on Windows, where the engine has no such setting, a switch that keeps WebRTC from sending UDP around the proxy. The page script that removes the constructors stays as a second line. | WebRTC sends UDP around a proxy and no CSP directive covers it. Page script cannot close it: a frame whose load the CSP blocked keeps an empty document with its own window, and no injected script runs there (measured). |
| 52 | macOS 14 is the minimum system. | The webview takes a proxy and a separate data store only from that version. |
| 53 | One task opens a path at a time. A second request by the user for a file that is still opening is dropped after two seconds; an outside request waits up to 30 seconds for the user's prompts and then fails. | Measured in review: an outside client that opened a file while the user's open waited on the passphrase prompt gave the file two copies in memory, whose saves refused each other. |
| 54 | macOS: the app menu has its own Quit item. It saves every document and quits. A window whose changes cannot be saved asks about them, as on a normal close, and the player stays. Quit from the Dock, logout and shutdown do not ask. | The system's own Quit item ends the app at once, also with changes that could not be saved. |
| 55 | An encrypted document carries a seal: a MAC under a key made from the DEK, over every entry but `mimetype`, the seal itself and the key file. Unlocking checks it and refuses the document when it does not match. The key wrap authenticates the claim "sealed", so the seal cannot be stripped. | Encryption alone protected the data and not the page: whoever could write the file could replace the page, which then got the unlocked data once the user typed the passphrase. The key file stays outside the seal so that a later version can add a wrap of a new kind. |
| 56 | An encrypted document without a seal is refused, in the player and in `blok read`. `blok seal <file>` seals it once, with the passphrase. No question in the player. | Found in review: with a question instead, whoever kept a copy from before the seal could put that copy back with another page, and the only barrier was a click on a warning that reads as harmless. |
| 57 | The seal changed how the key is wrapped without a new `formatVersion`: version 0.1.0 reports a wrong passphrase on a sealed document. | 0.1.0 had no users outside the project, and an old player that could open and save a sealed document would break its seal. |

## Format and encryption

| # | Decision | Why |
|---|---|---|
| 18 | Slices are exactly the schema files in `META-INF/schema/`; each slice needs a schema; `data/<slice>.json` is optional. | The schema is the contract for outside writes. |
| 19 | scrypt N=2^17, r=8, p=1 (unlock ~200 ms); AES-256-GCM per entry with AAD = document id + entry name; entry layout version byte + nonce + ciphertext + tag. | Moving an entry or mixing documents fails authentication. |
| 20 | `required` documents packed without a passphrase ask for a new one on first open and are encrypted on disk right away. | The runtime refuses to save such a document as plaintext; asking at open is clearer than failing at the first save. |
| 21 | Lock in an open window means closing the document (v0). | No separate locked view yet. |
| 22 | Plaintext slices are pretty-printed JSON; ZIP entries in a fixed order with 1980 timestamps. | Readable after unzip; identical input gives identical files. |
| 23 | `blok pack` takes two kinds of folder. With an `app/` directory it is a source folder: `blok.json` (manifest fields), `app/`, `schema/`, `data/`, anything else is an error. Without one the whole folder is the page. Dotfiles are skipped; a new document id per pack unless `--id`. | A build output packs as it is. |

## Player behavior

| # | Decision | Why |
|---|---|---|
| 24 | Same file opened again focuses its window, or shows the file again when another program replaced it and the page has nothing unsaved; a copy opens a new window. Matching is by real path, not by document id. | Copies share the id. A window over a replaced file could only fail its next save. |
| 25 | Outside JSON Patch: the runtime applies it to the saved value, validates and saves it. When the slice is the page's storage, the page loads again. | The caller's write must reach the file; the page holds its own copy of storage and cannot take a change to it. |
| 26 | One local socket per player, documents addressed by path, not one socket per document id. | Copies share the id, so per-id sockets would collide. |
| 27 | Save As starts next to the file. | |
| 28 | Menu actions are bound to the window that owns the menu on Linux and Windows; macOS (one app menu) uses the focused document. | Focus checks failed without a window manager and are fragile anyway. |
| 29 | Linux packages ship a desktop entry with `%F` and a shared-mime-info type (`*.blok` glob plus the ZIP magic). | Tauri's default desktop entry has no `%F`, so a double-click would not pass the file. |
| 30 | Release profile `lto`, `opt-level = "s"`, `strip`: 9.8 MB binary, 3.8 MB `.deb` on Linux arm64. | |
| 31 | The Angular example builds under Bun (`bun --bun ng build`). | Bun is the only JavaScript runtime the repo needs. |

## Outside access

| # | Decision | Why |
|---|---|---|
| 32 | One endpoint per player and user; JSON-RPC methods `hello`, `list_documents`, `describe`, `read_slice`, `write_slice`, `unlock`, `lock`. | One place to approve and revoke access. |
| 33 | A grant covers one slice, read or read and change (change includes read), and follows the connection. Its token works on a new connection only from the same program path. | The program path comes from the OS; a token copied to another program is useless. |
| 34 | The approval prompt preselects "Only this time". | Safest default; "until the document closes" is one click away. |
| 35 | `describe` and `list_documents` need no approval. | Manifest and schemas are plaintext in the file anyway. |
| 36 | Documents opened for outside clients have no window and close 15 minutes after their last request; a double-click gives them a window. | Keeps an unlocked document from staying in memory indefinitely. |
| 37 | The player exits 10 seconds after its last window, document, prompt and client are gone; `blok mcp` and `blok unlock` start it with `--background` when it is not running. | |
| 38 | The prompt shows the client's name, its program path, pid and the program that started it (e.g. the assistant behind `blok mcp`). | The name alone is self-declared. |
| 39 | MCP tools: `list_documents`, `describe_document`, `read_slice`, `write_slice`. Errors come back as tool results with the code (`DENIED`, `PATCH_FAILED`, …) so the assistant can react. | |
| 40 | `blok read` stays an offline inspection command that reads the file directly. | Reading is harmless; writes only go through the player. |
| 41 | A failed outside write is discarded, not kept as an unsaved change. | The caller got an error, so nothing must change. |
| 42 | Windows named pipe: owned by and open to the current user only (explicit owner and DACL), remote clients refused; the client checks the owner before it talks. | Another user could otherwise create the pipe first and answer in the player's place. |
| 49 | Outside access is off until the user turns it on under File > Outside Access (or from the start window); the choice is kept in `~/.blok/settings.json` (`BLOK_SETTINGS` overrides the path). While it is off the player does not bind the socket for outside clients, and the CLI reads the same file to say so instead of starting the player. | Most documents never need it, and an endpoint that does not exist cannot be attacked. The setting guards against exposure nobody asked for; a program running as the same user could change the file, as it could read the documents. |

## Build and packaging

| # | Decision | Why |
|---|---|---|
| 43 | `bun.lock` carries no registry host (`bun run lock:normalize`); installs use the configured registry. | A lockfile written against a registry mirror would break installs elsewhere. |
| 44 | Angular's disk cache is off in the example. | Under Bun its native cache module crashes; CI turns it off anyway. |
| 46 | `blok.json` and schemas are optional when packing: the name falls back to the page title, then the folder name, and a slice without a schema file gets one that accepts any value. A slice open to outside clients still needs its own schema. | The smallest document is an `index.html` and one command; the schema stays the contract where outside programs write. |
| 47 | Network is a pack-time choice: a document has none unless its manifest lists origins (`--allow-network` or `blok.json`), and `blok pack` prints the list. | The author decides once, visibly; the user still confirms at open. |
| 48 | `blok dev` polls the source folder, packs into one file with one id, and starts the player with it each time. | No watcher dependency, and the player needs no development mode. |
| 58 | `window.localStorage` of a page is the document: the player replaces it with an object kept in the slice `storage`, and `blok pack` declares that slice in every document. | A page written for a browser keeps its data in the file with no Blok code, and stock persistence tools give the data its structure. |
| 59 | A stored string that is the compact JSON of an object or array goes into the file as that value, and the player and the packer keep the member order of the JSON they read. A string that JSON cannot carry goes in as base64. | The file holds structure that outside programs and schemas can use, and the page still reads back its exact string. |
| 60 | The page reads its storage with a synchronous request to its own origin at each load, and writes carry the storage version they started from. | The first script of a page already needs the items, also after a reload; a page behind an outside write cannot overwrite it. |
| 61 | The player saves storage writes itself, at most 150 ms after the first unsaved one and when the window closes. A failed save is reported once and opens no dialog to pick a file. An outside write to storage loads the page again. | Saving on each write would rewrite the file on each keystroke; the page decides how often a save fails, so it must not decide how many dialogs open; a page has no way to take a change to storage it already read. |
| 62 | A window closes without a question. Only when its changes cannot be saved does it ask whether to close without them. | Everything is saved as it is written, so a question at each close would have nothing to ask about. |
| 63 | A pull request and `main` run the tests on Windows only; a version tag runs Linux, macOS and Windows. Linux and macOS are run before a push, on the developer's machines. | Three systems on each push cost more time and money than they found; Windows is the one system without a local machine. The run on `main` keeps the build cache that pull requests start from. |
