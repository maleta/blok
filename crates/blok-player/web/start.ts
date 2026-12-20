import { el } from './dom.ts'
import { invoke } from './tauri.ts'

const error = el('p', { className: 'error', hidden: true })
const open = el('button', { type: 'button', className: 'primary', textContent: 'Open document…' })

const access = el('button', { type: 'button', id: 'access', textContent: 'Outside access…' })
access.addEventListener('click', () => void invoke('player_access_show'))
open.addEventListener('click', async () => {
  error.hidden = true
  try {
    await invoke('player_open_dialog')
  } catch (err) {
    error.textContent = String(err)
    error.hidden = false
  }
})

document.getElementById('app')!.append(
  el(
    'main',
    { className: 'start' },
    el('h1', { textContent: 'Blok Player' }),
    el('p', { textContent: 'Open a .blok document, or double-click one in your file manager.' }),
    open,
    access,
    error,
  ),
)
