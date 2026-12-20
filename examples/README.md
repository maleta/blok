# Examples

Each folder is an ordinary project for its framework. The page holds no Blok code: it keeps its data in `localStorage`, and Blok Player keeps `localStorage` in the file.

Build all of them into `examples/dist/*.blok` from the repo root:

```sh
bun run examples
```

## Todo list

The smallest way to a document: build a web page and pack the output. There are no Blok files in these projects.

```sh
bun run build
blok pack dist -o todo.blok
```

| Example | How the page keeps the list | Packed folder |
|---|---|---|
| `todo-vue` | Pinia store with `pinia-plugin-persistedstate` | `dist` |
| `todo-react` | zustand store with the `persist` middleware | `dist` |
| `todo-angular` | a signal, written to `localStorage` in an `effect` | `dist/browser` |
| `todo-blokjs` | a BlokJS store, written to `localStorage` in a `watch` | `dist` |

## Blok tour

`full-vue` and `full-blokjs` are the same document in two frameworks. It shows and explains everything Blok offers: saving, starting data, rules for the data, copies, encryption, access for assistants, network and the sandbox.

These settings are not part of a web page, so the projects have a source folder that `blok pack blok` takes:

```
blok/blok.json              name, encryption, outside access, network
blok/schema/storage.json    rules for "storage", the localStorage of the page
blok/data/storage.json      starting data of the page
blok/schema/guide.json      rules for "guide", a slice that only outside programs can read
blok/data/guide.json        its data: notes for an assistant that works on the document
blok/app/                   build output, the page
```

The player asks about the network address of the tour each time you open it. Everything but the temperature button works without it.
