// Builds every example and packs it into examples/dist/<name>.blok. Run from the repo root.
import { $ } from 'bun'
import { mkdirSync } from 'node:fs'

/** The folder of each example that gets packed: the built page, or a source folder for the full ones. */
const folders = {
  'todo-blokjs': 'dist',
  'todo-vue': 'dist',
  'todo-react': 'dist',
  'todo-angular': 'dist/browser',
  'full-blokjs': 'blok',
  'full-vue': 'blok',
}

const only = process.argv.slice(2)
const examples = Object.entries(folders).filter(([name]) => only.length === 0 || only.includes(name))
mkdirSync('examples/dist', { recursive: true })
for (const [name, folder] of examples) {
  await $`bun run build`.cwd(`examples/${name}`)
  await $`cargo run -q -p blok-cli -- pack examples/${name}/${folder} -o examples/dist/${name}.blok`
}
