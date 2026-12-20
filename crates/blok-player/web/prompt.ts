import { el } from './dom.ts'
import { invoke } from './tauri.ts'

interface GrantRequest {
  client: string
  program: string | null
  parent: string | null
  pid: number | null
  path: string
  slice: string
  write: boolean
  locked: boolean
}

interface PromptParams {
  kind: 'unlock' | 'new' | 'grant'
  document: string
  request?: GrantRequest
}

declare global {
  interface Window {
    __blokPrompt: PromptParams
  }
}

const { kind, document: docName, request } = window.__blokPrompt
const error = el('p', { className: 'error', hidden: true })
const close = (): void => void invoke('player_prompt_cancel')

function showError(message: string): void {
  error.textContent = message
  error.hidden = message === ''
}

/** Runs `send` with the submit button disabled; a rejection is shown and `onError` resets the form. */
async function submitting(button: HTMLButtonElement, send: () => Promise<void>, onError: () => void): Promise<void> {
  const label = button.textContent
  button.disabled = true
  button.textContent = 'Working…'
  try {
    await send()
  } catch (err) {
    showError(String(err))
    onError()
  } finally {
    button.disabled = false
    button.textContent = label
  }
}

function passphraseForm(isNew: boolean): HTMLFormElement {
  const passphrase = el('input', { id: 'passphrase', type: 'password', placeholder: 'Passphrase', autocomplete: 'off' })
  const repeat = el('input', { id: 'repeat', type: 'password', placeholder: 'Repeat passphrase', autocomplete: 'off' })
  const submit = el('button', { type: 'submit', className: 'primary', textContent: isNew ? 'Encrypt' : 'Unlock' })
  const cancel = el('button', { type: 'button', textContent: 'Cancel' })
  cancel.addEventListener('click', close)
  const form = el(
    'form',
    { className: 'prompt' },
    el('h1', { textContent: isNew ? `Set a passphrase for "${docName}"` : `Unlock "${docName}"` }),
    passphrase,
    ...(isNew ? [repeat, el('p', { className: 'note', textContent: 'There is no recovery. If you lose the passphrase, the data is lost.' })] : []),
    error,
    el('div', { className: 'actions' }, cancel, submit),
  )
  form.addEventListener('submit', event => {
    event.preventDefault()
    showError('')
    if (!passphrase.value) return showError('Enter a passphrase.')
    if (isNew && passphrase.value !== repeat.value) return showError('The passphrases do not match.')
    void submitting(
      submit,
      () => invoke('player_prompt_submit', { passphrase: passphrase.value }),
      () => {
        passphrase.value = ''
        passphrase.focus()
      },
    )
  })
  queueMicrotask(() => passphrase.focus())
  return form
}

const LIFETIMES = [
  ['once', 'Only this time'],
  ['close', 'Until the document closes'],
  ['15m', 'For 15 minutes'],
] as const

function grantForm(req: GrantRequest): HTMLFormElement {
  const choices = LIFETIMES.map(([value, label], i) =>
    el('label', { className: 'choice' }, el('input', { type: 'radio', name: 'lifetime', id: `lifetime-${value}`, value, checked: i === 0 }), label),
  )
  const passphrase = el('input', { id: 'passphrase', type: 'password', placeholder: 'Passphrase', autocomplete: 'off' })
  const allow = el('button', { id: 'allow', type: 'submit', className: 'primary', textContent: 'Allow' })
  const deny = el('button', { id: 'deny', type: 'button', textContent: 'Deny' })
  deny.addEventListener('click', close)
  const program = req.program ? `${req.program}${req.pid ? ` (pid ${req.pid})` : ''}` : 'unknown program'

  const form = el(
    'form',
    { className: 'prompt' },
    el('h1', { textContent: `${req.client} wants to ${req.write ? 'read and change' : 'read'} "${req.slice}"` }),
    el('p', { textContent: `in "${docName}"` }),
    el('p', { className: 'note path', textContent: req.path }),
    el('p', { className: 'note', textContent: `Program: ${program}` }),
    ...(req.parent ? [el('p', { className: 'note', textContent: `Started by: ${req.parent}` })] : []),
    el('fieldset', {}, el('legend', { textContent: 'Allow access' }), ...choices),
    ...(req.locked ? [el('p', { className: 'note', textContent: 'The document is locked. Its passphrase unlocks it for this access.' }), passphrase] : []),
    error,
    el('div', { className: 'actions' }, deny, allow),
  )
  form.addEventListener('submit', event => {
    event.preventDefault()
    showError('')
    if (req.locked && !passphrase.value) return showError('Enter the passphrase.')
    const lifetime = form.querySelector<HTMLInputElement>('input[name=lifetime]:checked')?.value ?? 'once'
    void submitting(
      allow,
      () => invoke('player_grant_submit', { lifetime, passphrase: req.locked ? passphrase.value : null }),
      () => {
        passphrase.value = ''
      },
    )
  })
  // Enter or Space typed for another window must not approve a request that just appeared.
  allow.disabled = true
  setTimeout(() => (allow.disabled = false), 800)
  queueMicrotask(() => (req.locked ? passphrase : deny).focus())
  return form
}

document.addEventListener('keydown', event => {
  if (event.key === 'Escape') close()
})
document.getElementById('app')!.append(kind === 'grant' && request ? grantForm(request) : passphraseForm(kind === 'new'))
