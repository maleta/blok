// End-to-end tests of Blok Player through tauri-driver. Run with e2e/run-linux.sh (or a running tauri-driver).
import { afterEach, beforeAll, describe, expect, test } from 'bun:test'
import { $ } from 'bun'
import { cpSync, existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'
import { BLOK, copyOf, packFixture, packFull, packStorage, packTodos, PASSPHRASE, PLAYER, readSlice, readTodos, ROOT, waitForFile, waitForPlayerExit, work, type Todos } from './helpers'
import { Session } from './webdriver'

let session: Session | null = null
afterEach(endSession)

async function endSession(): Promise<void> {
  await session?.end()
  session = null
  await waitForPlayerExit()
}

beforeAll(async () => {
  await packFixture('probe')
  await packFixture('notes')
})

/** Adds one todo to the `existing` ones and ticks the first, through the page, then waits for both in the file. */
async function editTodos(s: Session, file: string, existing: number, passphrase?: string) {
  const step = (name: string) => process.env.E2E_DEBUG && console.log(`  ${new Date().toISOString().slice(11, 23)} ${name}`)
  step('wait for list')
  await s.waitFor(`return document.querySelector('form') !== null && document.querySelectorAll('li').length === ${existing}`)
  step('type')
  await s.type('input[type=text]', 'Written by e2e')
  step('submit')
  await s.click('form button[type=submit]')
  step('wait for the new item')
  await s.waitFor(`return document.querySelectorAll('li').length === ${existing + 1}`)
  step('tick')
  await s.click('li input[type=checkbox]')
  step('wait for file')
  return waitForFile(file, t => t.items.length === existing + 1 && t.items[0]!.done && t.items[existing]!.title === 'Written by e2e', passphrase)
}

describe.each(['todo-blokjs', 'todo-vue', 'todo-react', 'todo-angular'])('%s', example => {
  test('starts empty, saves edits into it, and keeps them across reopening', async () => {
    const file = copyOf(example)
    session = await Session.start(PLAYER, [file])
    await editTodos(session, file, 0)
    await endSession()

    session = await Session.start(PLAYER, [file])
    await session.waitFor("return document.querySelectorAll('li').length === 1")
    expect(await session.run<boolean>("return document.querySelector('li input[type=checkbox]').checked")).toBe(true)
  })
})

describe.each(['full-vue', 'full-blokjs'])('%s', example => {
  test('shows its starting data, saves edits, and cannot leave the sandbox', async () => {
    const file = await packFull(example)
    session = await Session.start(PLAYER, [file])
    await session.waitFor("return document.querySelectorAll('.tasks li').length === 3")
    await session.type('#save input[type=text]', 'Written by e2e')
    await session.click('#save button[type=submit]')
    await session.type('#save textarea', 'Noted by e2e')
    type Stored = { tasks: { items: Array<{ title: string }> }; note: string }
    const saved = (s: Stored) => s.tasks.items[3]?.title === 'Written by e2e' && s.note.includes('Noted by e2e')
    for (const deadline = Date.now() + 10000; !saved(await readSlice<Stored>(file, 'storage')) && Date.now() < deadline; ) await Bun.sleep(100)
    expect(saved(await readSlice<Stored>(file, 'storage'))).toBe(true)

    await session.click('#sandbox button')
    const results = await session.waitFor<string[]>("const all = [...document.querySelectorAll('.results strong')].map(e => e.textContent); return all.length > 0 && all")
    expect(results).toEqual(results.map(() => 'blocked'))
  })
})

describe('localStorage', () => {
  type Stored = { note?: unknown; plain?: string; half?: string } | null

  test('what a page puts there goes into the file and is there on the next opening', async () => {
    const file = await packStorage('local-storage.blok')
    session = await Session.start(PLAYER, [file])
    await session.waitFor("return document.getElementById('note') !== null")
    expect(await session.run<number>('return localStorage.length')).toBe(0)
    await session.run("localStorage.setItem('note', JSON.stringify({ text: 'kept', n: 1 })); localStorage.gone = 'x'; localStorage.plain = 'a string'")
    await session.run("localStorage.removeItem('gone'); localStorage.setItem('half', 'a\\ud83d')")
    for (const deadline = Date.now() + 10000; (await readSlice<Stored>(file, 'storage'))?.plain === undefined && Date.now() < deadline; ) await Bun.sleep(100)
    for (const deadline = Date.now() + 10000; (await readSlice<Stored>(file, 'storage'))?.half === undefined && Date.now() < deadline; ) await Bun.sleep(100)
    expect(await readSlice<Stored>(file, 'storage')).toEqual({ note: { text: 'kept', n: 1 }, plain: 'a string', half: '\u0000YQA92A==' })
    const full = "try { localStorage.setItem('big', 'x'.repeat(6 * 1024 * 1024)); return 'stored' } catch (err) { return err.name }"
    expect(await session.run<string>(full)).toBe('QuotaExceededError')
    await endSession()

    session = await Session.start(PLAYER, [file])
    expect(await session.waitFor<string>("return document.getElementById('note')?.textContent")).toBe('{"text":"kept","n":1}')
    expect(await session.run<string[]>('return [localStorage.plain, localStorage.key(1), String(Object.keys(localStorage))]')).toEqual(['a string', 'plain', 'note,plain,half'])
    expect(await session.run<boolean>("return localStorage.getItem('half') === 'a\\ud83d'")).toBe(true)
  })
})

describe('sandbox', () => {
  test('a document page reaches only its own files', async () => {
    session = await Session.start(PLAYER, [join(work, 'probe.blok')])
    const results = JSON.parse(await session.waitFor<string>('return document.body.dataset.probe')) as Record<string, string>
    if (process.env.E2E_DEBUG) console.log(results)
    const leaks = Object.entries(results).filter(([name, result]) => name !== 'kept' && result !== 'blocked')
    expect(leaks).toEqual([])
  })

  test('navigation away from the document is refused', async () => {
    session = await Session.start(PLAYER, [join(work, 'probe.blok')])
    await session.waitFor('return document.body.dataset.probe')
    await session.run("location.href = 'https://example.com/'")
    await Bun.sleep(1000)
    expect(await session.run<string>('return location.hostname')).toEndWith('.localhost')
    expect(await session.run<string | undefined>('return document.body.dataset.probe')).toBeDefined()
  })
})

describe('encryption', () => {
  test('an encrypted document opens after the passphrase prompt and saves encrypted', async () => {
    const file = await packTodos(['--password-stdin'])

    session = await Session.start(PLAYER, [file])
    await session.switchToTitle('Blok Player')
    await session.type('#passphrase', 'not it')
    await session.click('button[type=submit]')
    expect(await session.waitFor<string>("return !document.querySelector('.error').hidden && document.querySelector('.error').textContent")).toContain('wrong passphrase')
    await session.type('#passphrase', PASSPHRASE)
    await session.clickToClose('button[type=submit]')

    await session.switchToTitle('Todos')
    await editTodos(session, file, 2, PASSPHRASE)
    expect(readFileSync(file).includes('Written by e2e')).toBe(false)
  })

  test('a document that requires encryption asks for a new passphrase on first open', async () => {
    const file = await packTodos(['--encrypt', 'required'])
    expect(JSON.parse(await $`${BLOK} info ${file} --json`.quiet().text()).encrypted).toBe(false)

    session = await Session.start(PLAYER, [file])
    await session.switchToTitle('Blok Player')
    await session.type('#passphrase', PASSPHRASE)
    await session.type('#repeat', PASSPHRASE)
    await session.clickToClose('button[type=submit]')
    await session.switchToTitle('Todos')
    await session.waitFor("return document.querySelectorAll('li').length === 2")
    expect(JSON.parse(await $`${BLOK} info ${file} --json`.quiet().text()).encrypted).toBe(true)
    expect((await readTodos(file, PASSPHRASE)).items).toHaveLength(2)
  })
})

describe('a file replaced on disk', () => {
  test('opening it again shows the new content', async () => {
    const file = copyOf('notes', work)
    session = await Session.start(PLAYER, [file])
    await session.waitFor("return document.getElementById('status').textContent === 'Ready'")

    const source = join(work, 'notes-source')
    cpSync(join(ROOT, 'e2e', 'fixtures', 'notes', 'blok'), source, { recursive: true })
    writeFileSync(join(source, 'data', 'storage.json'), JSON.stringify({ notes: 'Packed again' }))
    await $`${BLOK} pack ${source} -o ${file}`.quiet()
    const [shown] = await session.windows()
    await Bun.spawn([PLAYER, file]).exited

    // The window over the old content closes once the new one is up.
    let windows = await session.windows()
    for (const deadline = Date.now() + 15000; (windows.length !== 1 || windows[0] === shown) && Date.now() < deadline; windows = await session.windows()) await Bun.sleep(150)
    expect(windows).toHaveLength(1)
    expect(windows[0]).not.toBe(shown)
    await session.switchTo(windows[0]!)
    await session.waitFor("return document.getElementById('text').value === 'Packed again'")
  })
})

describe('browser storage', () => {
  const marker = 'blok-e2e-kept-in-browser-storage'
  const forms = [Buffer.from(marker, 'utf8'), Buffer.from(marker, 'utf16le')]
  /** Where the player keeps browser profiles, or kept them in earlier versions. */
  const places = [
    process.env.XDG_RUNTIME_DIR && join(process.env.XDG_RUNTIME_DIR, 'blok-player'),
    join(homedir(), '.local', 'share', 'dev.blok.player'),
    process.env.LOCALAPPDATA && join(process.env.LOCALAPPDATA, 'dev.blok.player'),
  ].filter((dir): dir is string => !!dir)

  /** True when a file under `dir` holds the marker. A file that cannot be read fails the test: it may hold it. */
  function kept(dir: string): boolean {
    if (!existsSync(dir)) return false
    return readdirSync(dir, { withFileTypes: true, recursive: true }).some(entry => {
      if (!entry.isFile()) return false
      const file = join(entry.parentPath, entry.name)
      if (!existsSync(file)) return false
      const bytes = readFileSync(file)
      return forms.some(form => bytes.includes(form))
    })
  }

  /** Opens the probe, which stores the marker, and on Linux waits until the engine has written it to a file. */
  async function storeMarker(): Promise<Session> {
    const s = await Session.start(PLAYER, [join(work, 'probe.blok')])
    await s.waitFor('return document.body.dataset.probe')
    expect(JSON.parse(await s.run<string>('return document.body.dataset.probe')).kept).toBe('allowed: stored')
    if (process.platform === 'linux') {
      const written = () => {
        try {
          return places.some(kept)
        } catch {
          // The engine is still making its folders.
          return false
        }
      }
      for (const deadline = Date.now() + 15000; !written() && Date.now() < deadline; ) await Bun.sleep(250)
      expect(written()).toBe(true)
    }
    return s
  }

  test('what a page stored there is gone when the player runs again', async () => {
    session = await storeMarker()
    // Ending the session kills the player, the hardest case: nothing runs at exit.
    await endSession()

    session = await Session.start(PLAYER, [copyOf('notes', work)])
    await session.waitFor("return document.getElementById('status').textContent === 'Ready'")
    expect(places.filter(kept)).toEqual([])
  })
})
