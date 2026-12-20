import { el } from './dom.ts'
import { invoke } from './tauri.ts'

interface GrantView {
  token: string
  client: string
  program: string | null
  document: string
  path: string
  slice: string
  write: boolean
  minutesLeft: number | null
}

const enabled = el('input', { type: 'checkbox', id: 'enabled' })
const error = el('p', { className: 'error', hidden: true })
enabled.addEventListener('change', async () => {
  error.hidden = true
  try {
    await invoke('player_access_set', { enabled: enabled.checked })
  } catch (err) {
    error.textContent = String(err)
    error.hidden = false
  }
  await refresh()
})

const list = el('tbody')
const empty = el('p', { className: 'note', textContent: 'No program has access to a document right now.' })

function until(grant: GrantView): string {
  if (grant.minutesLeft === null) return 'until the document closes'
  return grant.minutesLeft <= 1 ? 'less than a minute' : `${grant.minutesLeft} more minutes`
}

function row(grant: GrantView): HTMLTableRowElement {
  const revoke = el('button', { type: 'button', textContent: 'Revoke' })
  revoke.addEventListener('click', async () => {
    await invoke('player_access_revoke', { token: grant.token })
    await refresh()
  })
  return el(
    'tr',
    {},
    el('td', {}, el('strong', { textContent: grant.client }), el('span', { className: 'note', textContent: grant.program ?? 'unknown program' })),
    el('td', {}, el('strong', { textContent: `${grant.write ? 'Read and change' : 'Read'} "${grant.slice}"` }), el('span', { className: 'note', textContent: grant.document })),
    el('td', { textContent: until(grant) }),
    el('td', {}, revoke),
  )
}

async function refresh(): Promise<void> {
  enabled.checked = await invoke<boolean>('player_access_state')
  const grants = await invoke<GrantView[]>('player_access_list')
  list.replaceChildren(...grants.map(row))
  empty.hidden = grants.length > 0 || !enabled.checked
}

document.getElementById('app')!.append(
  el(
    'main',
    { className: 'access' },
    el('h1', { textContent: 'Outside access' }),
    el('label', { className: 'choice' }, enabled, 'Let programs on this computer ask for access to documents'),
    el('p', { className: 'note', textContent: 'While this is off, Blok Player does not listen for other programs. While it is on, every program still needs your approval for each document.' }),
    error,
    el('p', { textContent: 'Programs you allowed to read or change documents. Locking or closing a document ends its access.' }),
    el('table', {}, list),
    empty,
  ),
)
void refresh()
setInterval(() => void refresh(), 2000)
