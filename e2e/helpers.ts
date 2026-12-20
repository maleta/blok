import { $ } from 'bun'
import { copyFileSync, cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

export const ROOT = resolve(import.meta.dir, '..')
const EXE = process.platform === 'win32' ? '.exe' : ''
export const PLAYER = join(ROOT, 'target', 'debug', `blok-player${EXE}`)
export const BLOK = join(ROOT, 'target', 'debug', `blok${EXE}`)
export const PASSPHRASE = 'correct horse battery'
export const work = mkdtempSync(join(tmpdir(), 'blok-e2e-'))

export type Todos = { items: Array<{ id?: string; title: string; done: boolean }> }

export function playerRunning(): Promise<boolean> {
  return process.platform === 'win32'
    ? $`tasklist /FI "IMAGENAME eq blok-player.exe" /NH`.quiet().text().then(out => out.includes('blok-player.exe'))
    : $`pgrep -x blok-player`.nothrow().quiet().then(r => r.exitCode === 0)
}

/** A lingering player would take over the next launch through single-instance hand-off. */
export async function waitForPlayerExit(timeoutMs = 10000): Promise<boolean> {
  const deadline = Date.now() + timeoutMs
  while ((await playerRunning()) && Date.now() < deadline) await Bun.sleep(100)
  return !(await playerRunning())
}

/** Builds a fixture's TypeScript page into its blok/app and packs it into the work folder. */
export async function packFixture(name: string): Promise<void> {
  const dir = join(import.meta.dir, 'fixtures', name)
  rmSync(join(dir, 'blok', 'app'), { recursive: true, force: true })
  const build = await Bun.build({ entrypoints: [join(dir, 'src', `${name}.ts`)], outdir: join(dir, 'blok', 'app'), target: 'browser', format: 'esm' })
  if (!build.success) throw new AggregateError(build.logs, `${name} build failed`)
  cpSync(join(dir, 'src', 'index.html'), join(dir, 'blok', 'app', 'index.html'))
  await $`${BLOK} pack ${join(dir, 'blok')} -o ${join(work, `${name}.blok`)}`.quiet()
}

/** Packs the storage fixture, a page that shows the `note` item of its localStorage, into a new file. */
export async function packStorage(name: string): Promise<string> {
  const file = join(work, name)
  await $`${BLOK} pack ${join(import.meta.dir, 'fixtures', 'storage')} -o ${file}`.quiet()
  return file
}

/** Packs the page of the Vue example with the todos fixture: two todos, a schema and outside access. Needs the built examples. */
export async function packTodos(flags: string[] = []): Promise<string> {
  const source = join(work, 'todos-source')
  cpSync(join(import.meta.dir, 'fixtures', 'todos'), source, { recursive: true })
  cpSync(join(ROOT, 'examples', 'todo-vue', 'dist'), join(source, 'app'), { recursive: true })
  const file = join(work, `todos-${crypto.randomUUID().slice(0, 8)}.blok`)
  const pack = flags.includes('--password-stdin') ? $`echo ${PASSPHRASE} | ${BLOK} pack ${source} -o ${file} ${flags}` : $`${BLOK} pack ${source} -o ${file} ${flags}`
  await pack.quiet()
  return file
}

/**
 * Packs a full example without its network addresses: the player asks about them in a system dialog, which
 * WebDriver cannot answer. Needs the built examples.
 */
export async function packFull(example: string): Promise<string> {
  const source = join(work, `${example}-source`)
  cpSync(join(ROOT, 'examples', example, 'blok'), source, { recursive: true })
  const manifest = join(source, 'blok.json')
  writeFileSync(manifest, JSON.stringify({ ...JSON.parse(readFileSync(manifest, 'utf8')), permissions: {} }))
  const file = join(work, `${example}-${crypto.randomUUID().slice(0, 8)}.blok`)
  await $`${BLOK} pack ${source} -o ${file}`.quiet()
  return file
}

export function copyOf(example: string, from = join(ROOT, 'examples', 'dist')): string {
  const target = join(work, `${example}-${crypto.randomUUID().slice(0, 8)}.blok`)
  copyFileSync(join(from, `${example}.blok`), target)
  return target
}

export async function readSlice<T = Todos>(file: string, slice: string, passphrase?: string): Promise<T> {
  const proc = passphrase === undefined ? $`${BLOK} read ${file} ${slice}` : $`echo ${passphrase} | ${BLOK} read ${file} ${slice} --password-stdin`
  return JSON.parse(await proc.quiet().text())
}

/** The todo list an example keeps in its localStorage, under the item `todos`. zustand wraps it in `state`. */
export function todosIn(storage: unknown): Todos {
  const todos = (storage as { todos?: Todos & { state?: Todos } } | null)?.todos
  return todos?.state ?? todos ?? { items: [] }
}

export async function readTodos(file: string, passphrase?: string): Promise<Todos> {
  return todosIn(await readSlice<unknown>(file, 'storage', passphrase))
}

export async function waitForFile(file: string, check: (todos: Todos) => boolean, passphrase?: string): Promise<Todos> {
  const deadline = Date.now() + 10000
  for (;;) {
    const todos = await readTodos(file, passphrase)
    if (check(todos)) return todos
    if (Date.now() > deadline) throw new Error(`file never matched: ${JSON.stringify(todos)}`)
    await Bun.sleep(150)
  }
}

/** Writes the player's outside-access setting; the player and the CLI under test read `BLOK_SETTINGS`. */
export function setOutsideAccess(on: boolean): void {
  const file = process.env.BLOK_SETTINGS
  if (!file) throw new Error('BLOK_SETTINGS must point at a scratch settings file before the driver starts')
  writeFileSync(file, JSON.stringify({ outsideAccess: on }))
}
