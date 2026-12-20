// Outside access end to end: `blok mcp` reads and changes documents, the user approves in the player.
import { afterEach, beforeAll, describe, expect, test } from 'bun:test'
import { $ } from 'bun'
import { realpathSync } from 'node:fs'
import { join } from 'node:path'
import { BLOK, packFixture, packFull, packStorage, packTodos, PASSPHRASE, PLAYER, readSlice, readTodos, setOutsideAccess, todosIn, waitForPlayerExit, work } from './helpers'
import { McpClient } from './mcp-client'
import { Session } from './webdriver'

let session: Session | null = null
let mcp: McpClient | null = null

afterEach(async () => {
  await mcp?.close()
  mcp = null
  await session?.end()
  session = null
  await waitForPlayerExit()
})

beforeAll(async () => {
  await packFixture('probe')
  setOutsideAccess(true)
})

/** Answers the approval prompt in the player. */
async function approve(s: Session, lifetime: 'once' | 'close' | '15m', heading: RegExp, passphrase?: string): Promise<void> {
  await s.switchToTitle('Blok Player')
  expect(await s.waitFor<string>("return document.querySelector('h1')?.textContent")).toMatch(heading)
  await s.click(`#lifetime-${lifetime}`)
  if (passphrase) await s.type('#passphrase', passphrase)
  await s.waitFor("return !document.getElementById('allow').disabled")
  await s.clickToClose('#allow')
}

async function openWithAssistant(file: string): Promise<{ s: Session; m: McpClient }> {
  session = await Session.start(PLAYER, [file])
  await session.waitFor("return document.querySelectorAll('li').length === 2")
  mcp = await McpClient.start([BLOK, 'mcp'])
  return { s: session, m: mcp }
}

const addTodo = (id: string, title: string) => [{ op: 'add', path: '/todos/items/-', value: { id, title, done: false } }]

describe('outside access through blok mcp', () => {
  test('reads and changes an open document after approval, and the page updates', async () => {
    const file = await packTodos()
    const { s, m } = await openWithAssistant(file)

    const tools = (await m.request('tools/list', {})) as { tools: Array<{ name: string }> }
    expect(tools.tools.map(t => t.name).sort()).toEqual(['describe_document', 'list_documents', 'read_slice', 'write_slice'])
    expect((await m.call('list_documents')).value).toEqual([expect.objectContaining({ path: realpathSync.native(file), window: true, read: ['storage'], write: ['storage'] })])
    const described = (await m.call('describe_document', { path: file })).value as { slices: Array<{ name: string; writable: boolean; schema: { type: string } }> }
    expect(described.slices).toEqual([expect.objectContaining({ name: 'storage', writable: true, schema: expect.objectContaining({ type: 'object' }) })])

    const reading = m.call('read_slice', { path: file, slice: 'storage' })
    await approve(s, 'close', /wants to read "storage"/)
    expect(todosIn((await reading).value).items).toHaveLength(2)

    const writing = m.call('write_slice', { path: file, slice: 'storage', patch: addTodo('mcp', 'Added by the assistant') })
    await approve(s, 'close', /wants to read and change "storage"/)
    expect(todosIn((await writing).value).items).toHaveLength(3)
    expect((await readTodos(file)).items[2]!.title).toBe('Added by the assistant')
    await s.switchToTitle('Todos')
    await s.waitFor("return document.querySelectorAll('li').length === 3")

    const tick = await m.call('write_slice', {
      path: file,
      slice: 'storage',
      patch: [{ op: 'test', path: '/todos/items/0/done', value: false }, { op: 'replace', path: '/todos/items/0/done', value: true }],
    })
    expect(tick.ok).toBe(true)
    await s.waitFor("return document.querySelector('li input[type=checkbox]').checked")

    const stale = await m.call('write_slice', { path: file, slice: 'storage', patch: [{ op: 'test', path: '/todos/items/0/done', value: false }] })
    expect(stale).toMatchObject({ ok: false })
    expect(stale.text).toContain('PATCH_FAILED')

    const invalid = await m.call('write_slice', { path: file, slice: 'storage', patch: [{ op: 'add', path: '/todos/extra', value: 1 }] })
    expect(invalid.text).toContain('INVALID_DATA')
  })

  test.each([
    ['its own address', ''],
    ['a history route', "history.pushState(null, '', '/settings/view')"],
  ])('a change to storage loads a page on %s again, and the page writes on from there', async (_, navigate) => {
    const file = await packStorage('outside-storage.blok')
    session = await Session.start(PLAYER, [file])
    await session.waitFor("return document.getElementById('note') !== null")
    await session.run(`localStorage.setItem('mine', 'from the page'); window.before = true; ${navigate}`)
    mcp = await McpClient.start([BLOK, 'mcp'])

    const writing = mcp.call('write_slice', { path: file, slice: 'storage', patch: [{ op: 'add', path: '/note', value: 'from outside' }] })
    await approve(session, 'close', /wants to read and change "storage"/)
    expect((await writing).value).toEqual({ mine: 'from the page', note: 'from outside' })
    await session.switchToTitle('Storage')
    expect(await session.waitFor<string>("return !window.before && document.getElementById('note')?.textContent")).toBe('from outside')
    expect(await session.run<string>('return location.pathname')).toBe('/')

    await session.run("localStorage.setItem('mine', 'after the reload')")
    type Stored = { mine?: string; note?: string } | null
    for (const deadline = Date.now() + 10000; (await readSlice<Stored>(file, 'storage'))?.mine !== 'after the reload' && Date.now() < deadline; ) await Bun.sleep(100)
    expect(await readSlice<Stored>(file, 'storage')).toEqual({ mine: 'after the reload', note: 'from outside' })
  })

  test.each(['full-vue', 'full-blokjs'])('%s: an assistant reads the guide and adds a task, and the page shows it', async example => {
    const file = await packFull(example)
    session = await Session.start(PLAYER, [file])
    await session.waitFor("return document.querySelectorAll('.tasks li').length === 3")
    mcp = await McpClient.start([BLOK, 'mcp'])

    const reading = mcp.call('read_slice', { path: file, slice: 'guide' })
    await approve(session, 'close', /wants to read "guide"/)
    expect((await reading).value).toHaveProperty('tasks')

    const task = { id: 'mcp', title: 'Added by the assistant', priority: 'normal', done: false }
    const writing = mcp.call('write_slice', { path: file, slice: 'storage', patch: [{ op: 'add', path: '/tasks/items/-', value: task }] })
    await approve(session, 'close', /wants to read and change "storage"/)
    expect((await writing).ok).toBe(true)
    await session.switchToTitle('Blok tour')
    await session.waitFor("return document.querySelectorAll('.tasks li').length === 4")
  })

  test('a denied request fails without touching the file', async () => {
    const file = await packTodos()
    const { s, m } = await openWithAssistant(file)
    const writing = m.call('write_slice', { path: file, slice: 'storage', patch: addTodo('x', 'Never') })
    await s.switchToTitle('Blok Player')
    await s.clickToClose('#deny')
    const result = await writing
    expect(result.ok).toBe(false)
    expect(result.text).toContain('DENIED')
    expect((await readTodos(file)).items).toHaveLength(2)
  })

  test('a client without access cannot close a document window', async () => {
    const file = await packTodos()
    const { s } = await openWithAssistant(file)
    const lock = await $`${BLOK} lock ${file}`.nothrow().quiet()
    expect(lock.exitCode).not.toBe(0)
    expect(lock.stderr.toString()).toContain('open in a window')
    expect(await s.run<number>("return document.querySelectorAll('li').length")).toBe(2)
  })

  test('slices the manifest does not expose are refused without asking', async () => {
    const file = await packTodos()
    const { m } = await openWithAssistant(file)
    const result = await m.call('read_slice', { path: join(work, 'probe.blok'), slice: 'probe' })
    expect(result.ok).toBe(false)
    expect(result.text).toContain('NOT_EXTERNAL')
  })

  test('a closed encrypted document opens in the background, unlocked by the approval', async () => {
    const shown = await packTodos()
    const secret = await packTodos(['--password-stdin'])
    const { s, m } = await openWithAssistant(shown)

    const reading = m.call('read_slice', { path: secret, slice: 'storage' })
    await approve(s, 'once', /wants to read "storage"/, PASSPHRASE)
    expect(todosIn((await reading).value).items).toHaveLength(2)
    const docs = (await m.call('list_documents')).value as Array<{ path: string; window: boolean; locked: boolean }>
    expect(docs).toContainEqual(expect.objectContaining({ path: realpathSync.native(secret), window: false, locked: false }))

    await $`${BLOK} lock ${secret}`.quiet()
    const after = (await m.call('list_documents')).value as Array<{ path: string }>
    expect(after.map(d => d.path)).not.toContain(realpathSync.native(secret))
  })
})

test('blok mcp starts the player in the background, which exits when no longer used', async () => {
  expect(await waitForPlayerExit()).toBe(true)
  expect(await $`${BLOK} status`.quiet().text()).toContain('not running')
  mcp = await McpClient.start([BLOK, 'mcp'], { ...process.env, BLOK_PLAYER: PLAYER })
  expect((await mcp.call('list_documents')).value).toEqual([])
  await mcp.close()
  mcp = null
  expect(await waitForPlayerExit(25000)).toBe(true)
})

test('outside access is off until the user turns it on in the player', async () => {
  setOutsideAccess(false)
  try {
    expect(await waitForPlayerExit()).toBe(true)
    const refused = await $`${BLOK} status`.nothrow().quiet()
    expect(refused.exitCode).not.toBe(0)
    expect(refused.stderr.toString()).toContain('outside access is turned off')
    mcp = await McpClient.start([BLOK, 'mcp'], { ...process.env, BLOK_PLAYER: PLAYER })
    expect((await mcp.call('list_documents')).text).toContain('OUTSIDE_ACCESS_OFF')
    expect(await waitForPlayerExit(1000)).toBe(true)

    session = await Session.start(PLAYER, [])
    // The start window comes up a moment after the player.
    await session.switchToTitle('Blok Player')
    await session.waitFor("return !!document.getElementById('access')")
    await session.click('#access')
    await session.switchToTitle('Outside Access')
    expect(await session.run<boolean>("return document.getElementById('enabled').checked")).toBe(false)
    await session.click('#enabled')
    // The click returns before the player has bound the socket.
    let listed = await mcp.call('list_documents')
    for (const deadline = Date.now() + 10000; !listed.ok && Date.now() < deadline; listed = await mcp.call('list_documents')) await Bun.sleep(150)
    expect(listed.value).toEqual([])

    await session.click('#enabled')
    await session.waitFor("return !document.getElementById('enabled').checked")
    expect((await mcp.call('list_documents')).text).toContain('OUTSIDE_ACCESS_OFF')
  } finally {
    setOutsideAccess(true)
  }
})
