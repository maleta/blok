// `window.localStorage` of a document page, kept in the document's `storage` slice instead of the browser profile.
import { invoke } from './tauri.ts'

type Loaded = { version: number; items: Record<string, unknown> }

/** Browsers stop near this many characters of keys and values. */
const QUOTA = 5 * 1024 * 1024

/** The document's storage, or `null` when the document has none. Synchronous: the page reads it in its first script. */
function load(): Loaded | null {
  try {
    const request = new XMLHttpRequest()
    request.open('GET', `${location.origin}/__blok/storage`, false)
    request.send()
    return request.status === 200 ? (JSON.parse(request.responseText) as Loaded) : null
  } catch {
    return null
  }
}

/** Starts a file string that holds UTF-16 code units in base64, for a string JSON text cannot carry as it is. */
const RAW = '\u0000'

/**
 * The form of an item in the file. The compact JSON of an object or array goes in as that value, so the file
 * holds structure. A string with a lone surrogate, or one that starts like the raw form, goes in raw.
 */
function stored(value: string): unknown {
  if (value.startsWith(RAW) || !value.isWellFormed()) {
    let bytes = ''
    for (let i = 0; i < value.length; i++) {
      const unit = value.charCodeAt(i)
      bytes += String.fromCharCode(unit & 0xff, unit >> 8)
    }
    return RAW + btoa(bytes)
  }
  try {
    const parsed: unknown = JSON.parse(value)
    if (parsed !== null && typeof parsed === 'object' && JSON.stringify(parsed) === value) return parsed
  } catch {}
  return value
}

/** The string the page stored, from its form in the file. */
function restored(value: unknown): string {
  if (typeof value !== 'string') return JSON.stringify(value)
  if (!value.startsWith(RAW)) return value
  const bytes = atob(value.slice(RAW.length))
  let text = ''
  for (let i = 0; i < bytes.length; i += 2) text += String.fromCharCode(bytes.charCodeAt(i) | (bytes.charCodeAt(i + 1) << 8))
  return text
}

/** The address of the file this page was loaded from. A page with history routes shows addresses that are no file. */
const served = location.pathname + location.search

/** Loads the page again from its file; an address that is no file would leave the old page in place. */
function reload(): void {
  history.replaceState(null, '', served + location.hash)
  location.reload()
}

export function install(): void {
  // The player sends this event after an outside program changed the storage.
  window.addEventListener('blok:reload', reload)
  const loaded = load()
  if (!loaded) return
  const data = new Map(Object.entries(loaded.items).map(([key, value]) => [key, restored(value)]))
  let size = 0
  for (const [key, value] of data) size += key.length + value.length

  // One write is on its way at a time, so the player takes them in the order the page made them.
  let state: 'idle' | 'queued' | 'sending' | 'behind' = 'idle'
  const send = (): void => {
    state = 'sending'
    const items = Object.fromEntries([...data].map(([key, value]) => [key, stored(value)]))
    invoke('blok_storage_write', { items, version: loaded.version })
      .catch((err: { code?: string }) => {
        // An outside program changed the storage: the page starts again from it.
        if (err?.code === 'STALE') reload()
        else console.error('[blok] storage is not saved', err)
      })
      .finally(() => {
        const behind = state === 'behind'
        state = 'idle'
        if (behind) send()
      })
  }
  const save = (): void => {
    if (state === 'sending') state = 'behind'
    if (state !== 'idle') return
    state = 'queued'
    queueMicrotask(send)
  }

  const api = {
    getItem: (key: string): string | null => data.get(String(key)) ?? null,
    setItem(key: string, value: string): void {
      key = String(key)
      value = String(value)
      const old = data.get(key)
      const next = size + value.length - (old === undefined ? -key.length : old.length)
      if (next > QUOTA) throw new DOMException('The quota has been exceeded.', 'QuotaExceededError')
      if (old === value) return
      size = next
      data.set(key, value)
      save()
    },
    removeItem(key: string): void {
      key = String(key)
      const old = data.get(key)
      if (old === undefined) return
      size -= key.length + old.length
      data.delete(key)
      save()
    },
    clear(): void {
      if (data.size === 0) return
      size = 0
      data.clear()
      save()
    },
    key: (index: number): string | null => [...data.keys()][index] ?? null,
    get length(): number {
      return data.size
    },
  }

  const item = (prop: string | symbol): prop is string => typeof prop === 'string' && !(prop in api) && data.has(prop)
  const storage = new Proxy(api, {
    get: (target, prop) => (item(prop) ? data.get(prop) : Reflect.get(target, prop, target)),
    set(target, prop, value) {
      target.setItem(String(prop), String(value))
      return true
    },
    deleteProperty(target, prop) {
      target.removeItem(String(prop))
      return true
    },
    has: (target, prop) => prop in target || item(prop),
    ownKeys: () => [...data.keys()],
    getOwnPropertyDescriptor: (_, prop) => (item(prop) ? { value: data.get(prop), writable: true, enumerable: true, configurable: true } : undefined),
  })
  Object.defineProperty(window, 'localStorage', { value: storage })
}
