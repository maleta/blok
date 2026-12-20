# Blok format, version 0

A `.blok` file is one ZIP that carries a web app, the JSON Schemas of its data, and the data itself, optionally encrypted. A runtime (Blok Player) shows the app and is the only writer of the file. MUST, SHOULD and MAY are used as in RFC 2119.

## 1. Container

- A ZIP archive (PKWARE APPNOTE). Entries are stored or deflated. ZIP-level encryption, zip64 and multi-disk archives are not used.
- The first entry is `mimetype`: stored, no extra field, content `application/x-blok+zip` (ASCII, no newline). Bytes 30 to 37 of the file are therefore `mimetype` and bytes 38 to 59 the media type, which OS type detection can use as a magic number.
- Entry names are UTF-8 relative paths with `/` separators, at most 512 bytes, without empty, `.` or `..` segments, `\`, `:` or NUL. Names are unique. Local and central headers agree, and entries do not overlap.
- Readers MUST reject archives over 10,000 entries, 64 MiB uncompressed per entry or 256 MiB in total.
- Readers MUST keep entries they do not understand when they save, and otherwise ignore them.

| Entry | Content |
|---|---|
| `mimetype` | media type, first entry |
| `META-INF/manifest.json` | manifest, section 2 |
| `META-INF/schema/<slice>.json` | JSON Schema of one slice, section 3 |
| `META-INF/keys.json` | only when the data is encrypted, section 4 |
| `META-INF/seal.json` | only when the data is encrypted, section 4 |
| `app/**` | the page and its assets |
| `data/<slice>.json` | the value of one slice |

Writers SHOULD order entries as: `mimetype`, the manifest, the rest of `META-INF/`, `app/`, `data/`, anything else, each group by name.

## 2. Manifest

`META-INF/manifest.json` is a JSON object. Fields not listed here are ignored and kept.

| Field | Type | Rule |
|---|---|---|
| `formatVersion` | integer | `0`. Readers reject other values (`UNSUPPORTED_FORMAT`). |
| `id` | string | Lowercase hyphenated UUID. Copies of a file share it. |
| `name` | string | Non-empty display name. |
| `entry` | string | Page to open, under `app/`. Default `app/index.html`. The entry MUST exist. |
| `encryption` | `"off"` \| `"optional"` \| `"required"` | Default `"off"`. Section 4. |
| `external.read` | string[] | Slices outside clients may read. Default `[]`. |
| `external.write` | string[] | Slices outside clients may change; a subset of `external.read`. Default `[]`. |
| `permissions.network` | string[] | `https` origins the page may contact once the user allows it: `https://host` or `https://host:port` with a lowercase DNS name, no wildcards. Default `[]`. |

Every slice named in `external` MUST have a schema.

## 3. Slices

- A slice name matches `^[a-z][a-z0-9_-]{0,63}$`.
- The slices of a document are exactly the files in `META-INF/schema/`. A `data/` entry without a schema makes the container invalid.
- A schema is a JSON Schema object. Its `$schema` selects the draft; without it, 2020-12 applies. Remote and file `$ref`s are not resolved.
- `data/<slice>.json` is optional. Without it the slice has no data and the app uses its own initial value.
- A slice value is UTF-8 JSON that MUST validate against the slice's schema, on read and on every write.

## 4. Encryption

`META-INF/keys.json` is present exactly when every `data/` entry is encrypted. It MUST NOT be present when `encryption` is `"off"`.

**Entries.** A random 256-bit data key (DEK) encrypts each `data/` entry with AES-256-GCM:

```
byte 0       0x01 (entry version)
bytes 1-12   nonce, random for every write
bytes 13-    ciphertext followed by the 16-byte tag
AAD          UTF-8 of <manifest id> NUL <entry name>, e.g. "0b5f…6f\0data/todos.json"
```

Encrypted entries are stored, not deflated. The AAD makes an entry fail authentication when it is moved to another name or another document.

**Key file.**

```json
{
  "version": 1,
  "wraps": [
    {
      "kind": "passphrase",
      "kdf": { "name": "scrypt", "N": 131072, "r": 8, "p": 1, "salt": "<base64, 16 bytes>" },
      "iv": "<base64, 12 bytes>",
      "wrapped": "<base64, wrapped DEK followed by the GCM tag>"
    }
  ]
}
```

- KEK = scrypt(NFC(passphrase), salt, N, r, p, 32 bytes). The DEK is wrapped with AES-256-GCM under the KEK, AAD = UTF-8 of `blok-keywrap` NUL `<manifest id>`.
- Unlocking tries each wrap of a kind the reader knows. A reader ignores other kinds and unknown fields, and a writer keeps them when it rewrites `keys.json`. Readers MUST refuse a key file with N below 2^14 or above 2^20, N·r above 2^21 (256 MiB), p above 4, a salt outside 16 to 64 bytes, or more than 8 passphrase wraps.
- Changing the passphrase rewrites only `keys.json`. Every copy made after that keeps its own passphrase, but shares the DEK of the file it was copied from.
- Changing the passphrase does not change the DEK. Whoever knows an old passphrase and kept an old copy of the file can decrypt every later version of it.
- Policies: `off` never encrypts. `optional` allows both plaintext and encrypted data, as the user chooses. `required` means a runtime MUST NOT save plaintext data; a packer MAY write plaintext initial data, which the runtime encrypts on first open.
- Not encrypted: `mimetype`, the manifest, schemas, `app/`, entry names and sizes.
- **Seal.** A writer that holds the DEK writes `META-INF/seal.json`, `{ "version": 1, "mac": "<base64>" }`, with every save. The MAC is HMAC-SHA-256 under the key HMAC-SHA-256(DEK, UTF-8 of `blok-seal-key` NUL `<manifest id>`). Its input is `blok-seal-v1` followed, for every entry except `mimetype`, the seal and `META-INF/keys.json`, in the byte order of their UTF-8 names, by: the length of the name in bytes (8 bytes, big-endian), the name, and the SHA-256 of the content of the entry: its uncompressed bytes, which for a `data/` entry are the ciphertext.
- A passphrase wrap of a sealed document carries `"sealed": true` and is wrapped with the AAD `blok-keywrap-sealed` NUL `<manifest id>`, so the claim cannot be removed without the passphrase.
- A reader that unlocks through a sealed wrap MUST check the seal and refuse the document (`TAMPERED`) when it is missing or does not match. So whoever can write the file but never knew a passphrase cannot replace `app/`, widen `external` or `permissions`, or change, move, remove or roll back a single `data/` entry.
- A wrap without `"sealed"` comes from before seals; nothing vouches for such a document. A reader MUST refuse it (`UNSEALED`). A tool MAY seal it once, at the user's explicit request and with the passphrase (`blok seal`).
- Not covered: the file as a whole can be replaced by an older version of itself, seal included. Whoever knows or once knew a passphrase holds the DEK and can write a valid seal. The key file is outside the seal, so an older key file of the same document can be put back, which makes an earlier passphrase work again. An unencrypted document has no key to seal with; anyone who can write it can change it. That includes turning an encrypted document into an unencrypted one with other data: it then opens without a passphrase, so a document that stops asking for its passphrase is not the one that was saved. And a file from before seals can be put in the place of a sealed one; it is refused as `UNSEALED`, and sealing it then would accept whatever page it holds.
- A lost passphrase means lost data. There is no recovery.

## 5. Saving

A runtime writes the whole container to a new temporary file in the same folder, flushes it, and renames it over the original. When the location cannot be written, it tells the user, who keeps the changes with Save As. When another program changed the file since the runtime read it, the save fails with `CHANGED_ON_DISK` and the user decides through Save As.

## 6. Page API

The page API is `window.localStorage`. The runtime gives the page no other object and no call to load or save: a page written for a browser is a document as it is.

In a document that has a slice named `storage`, `window.localStorage` of the page is this slice. `blok pack` declares the slice in every document. Other slices are not reachable from the page; they are data for outside clients and tools.

- The slice value is an object with one member for each item. The page reads back the string it wrote:
  - an item whose string is the compact JSON text of an object or an array is kept as that value;
  - an item that JSON text cannot carry as it is (a lone surrogate), or that starts with U+0000, is kept as U+0000 followed by the base64 of its UTF-16 code units, low byte first;
  - every other item is kept as the string.
- A member that is not a string, put there by `data/storage.json` or an outside client, reaches the page as its JSON text.
- An entry page named `index.html` opens at the address of its folder: `/` for the default entry.
- The items are there when the first script of the page runs. A write is saved into the file a moment later, without a call from the page, and when the window closes or the runtime exits. When a save fails, the runtime tells the user once and the items stay in memory; Save As writes them to another file, and a window with such items asks before it closes. A write that the document refuses (the slice's schema) is not kept; the runtime tells the user, and the window asks before it closes.
- The items hold at most 5 MiB of UTF-16 code units, keys included. A write past that throws `QuotaExceededError`, as in a browser.
- An outside write is a JSON Patch document that the runtime applies to the saved value, validates and saves. A caller that needs a precondition uses the `test` operation. After an outside write to the slice, the runtime loads the page again from the address it was first loaded from, with the current fragment, so the page starts from the new items. A page write made before that load is dropped.
- The runtime keeps the path `__blok/` of the document's origin for itself; a file of the page under `app/__blok/` is not served.
- A frame of the page, and `sessionStorage` and IndexedDB, are not covered: what the page puts there is browser storage (section 7).

## 7. Runtime requirements

Document code is untrusted. A conforming runtime:

- serves only entries under `app/` to the page, and never `META-INF/` or `data/`; the `storage` slice reaches the page as its `localStorage` (section 6);
- gives each open document its own origin;
- allows the page to load only its own origin, plus `permissions.network` origins the user allowed for this session;
- gives a document without allowed origins no network at all, below the page: a content policy alone does not stop name lookups or connection hints;
- allows no `eval`, no frames, no navigation outside the document's origin, no new windows and no downloads;
- keeps nothing a page wrote outside the file: it removes the browser storage of a page (IndexedDB, `sessionStorage` and the like) when it exits, or when it runs the next time at the latest;
- asks for passphrases and approvals only in its own windows, never inside a document page;
- lets outside clients reach only the slices in `external`, only through the runtime and only after the user approves (section 8).

## 8. Outside access

Outside clients (`blok mcp`, the `blok` CLI's `status`, `unlock` and `lock`, other programs) do not open the file themselves; they ask the runtime.

`external` and approvals govern access through the runtime. They do not protect the file: a program that can read it, and knows the passphrase when it is encrypted, can read every slice. `blok read` does exactly that, as an offline inspection command.

- **Off by default:** a runtime serves the channel only after the user turned outside access on in the runtime. Turning it off ends every connection and grant and closes documents that were open only for outside clients. While it is off, clients fail with `OUTSIDE_ACCESS_OFF`.
- **Channel:** newline-delimited JSON-RPC 2.0 over a per-user endpoint: `~/.blok/run/player.sock` (folder 0700, socket 0600) or the named pipe `\\.\pipe\blok-player-<user>` on Windows, which is owned by and open to that user only and refuses remote clients; a client refuses a pipe owned by anyone else. `BLOK_SOCKET` overrides it.
- **Identity:** the runtime takes the client's process id and program path from the OS. The name a client gives in `hello` is only a label.
- **Methods:**

| Method | Params | Result | Approval |
|---|---|---|---|
| `hello` | `{ client }` | `{ player }` | no |
| `list_documents` | `{}` | open documents: path, name, id, `window`, `encrypted`, `locked`, exposed `read` and `write` slices | no |
| `describe` | `{ path }` | name, id, `encrypted`, and for each exposed slice its name, `writable` and schema | no |
| `read_slice` | `{ path, slice, token? }` | `{ value, token }` | yes |
| `write_slice` | `{ path, slice, patch, token? }` | `{ value, token }`; the patch is RFC 6902, validated and saved | yes |
| `unlock` | `{ path }` | `{ unlocked }`; the passphrase is typed in the runtime | passphrase |
| `lock` | `{ path }` | `{ locked }`; closes the document and ends its grants | none for a document without a window; a grant on the document when it is open in a window |

- **Grants:** one client, one document, one slice, read or read and change, for once, until the document closes, or 15 minutes. A grant follows the connection; its token lets a new connection from the same program reuse it. Locking or closing the document ends every grant on it. The user can list and revoke grants in the runtime.
- A runtime limits how many approval requests wait for the user at once and denies the rest.
- A document that is not open is opened without a window for the request, and closed 15 minutes after its last outside request or when that request is refused. When it is locked, the approval asks for its passphrase.

## 9. Error codes

`INVALID_CONTAINER`, `INVALID_MANIFEST`, `UNSUPPORTED_FORMAT`, `TOO_LARGE`, `UNKNOWN_SLICE`, `INVALID_DATA`, `PATCH_FAILED`, `LOCKED`, `BAD_PASSPHRASE`, `TAMPERED`, `UNSEALED`, `ENCRYPTION_OFF`, `ENCRYPTION_REQUIRED`, `READ_ONLY`, `CHANGED_ON_DISK`, `IO`; for a page's storage write also `NOT_OPEN` and `STALE`; in outside access also `DENIED`, `NOT_EXTERNAL`, `NOT_FOUND`, `BAD_REQUEST`, `PLAYER_UNAVAILABLE`, `OUTSIDE_ACCESS_OFF`.

## 10. Versioning

`formatVersion` changes only for incompatible changes. Compatible additions (new manifest fields, new wrap kinds) keep version 0, and readers ignore what they do not know.

Two changes were made without a new version, before the format had users:

- The seal (section 4). A reader from before it cannot unlock a sealed document and reports a wrong passphrase.
- The page API (section 6) took the place of an object named `window.blokHost`. A page written for that object opens without its data and cannot save; the data stays in the file, where `blok read` shows it. A document without a slice named `storage` has only browser storage, so what its page writes is gone after the window closes.
