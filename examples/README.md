# Todo examples

The same todo list as a `.blok` document in four UI stacks. Each page is ordinary code for its framework and holds no Blok code: it keeps the list in `localStorage`, and Blok Player keeps `localStorage` in the file.

| Example | How the page keeps the list |
|---|---|
| `todo-vue` | Pinia store with `pinia-plugin-persistedstate` |
| `todo-react` | zustand store with the `persist` middleware |
| `todo-angular` | a signal, written to `localStorage` in an `effect` |
| `todo-blokjs` | a BlokJS store, written to `localStorage` in a `watch` |

Each folder also has a `blok/` source folder that `blok pack` turns into the document:

```
blok/blok.json              manifest fields: name, encryption, external access
blok/schema/storage.json    JSON Schema of the "storage" slice, which is localStorage; needed because outside clients may write it
blok/data/storage.json      initial data
blok/app/                   build output, the document's page
```

Build all four into `examples/dist/*.blok` from the repo root:

```sh
bun run examples
```
