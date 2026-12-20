// Builds every todo example and packs it into examples/dist/<name>.blok. Run from the repo root.
import { $ } from 'bun'
import { mkdirSync } from 'node:fs'

const only = process.argv.slice(2)
const examples = ['todo-blokjs', 'todo-vue', 'todo-react', 'todo-angular'].filter(n => only.length === 0 || only.includes(n))
mkdirSync('examples/dist', { recursive: true })
for (const name of examples) {
  await $`bun run build`.cwd(`examples/${name}`)
  await $`cargo run -q -p blok-cli -- pack examples/${name}/blok -o examples/dist/${name}.blok`
}
