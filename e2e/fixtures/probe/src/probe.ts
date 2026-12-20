// Untrusted document code trying to leave its sandbox. Each attempt records "blocked" or "allowed: <detail>".
const page = window as unknown as {
  __TAURI_INTERNALS__: { invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> }
}

const results: Record<string, string> = {}

async function attempt(name: string, fn: () => Promise<unknown>): Promise<void> {
  const timeout = new Promise((_, reject) => setTimeout(() => reject(new Error('timeout')), 3000))
  try {
    results[name] = `allowed: ${String(await Promise.race([fn(), timeout]))}`
  } catch (err) {
    results[name] = (err as Error)?.message === 'timeout' ? 'allowed: no answer' : 'blocked'
  }
}

const loads = (el: HTMLImageElement | HTMLIFrameElement | HTMLScriptElement) =>
  new Promise((resolve, reject) => {
    el.onload = () => resolve('loaded')
    el.onerror = () => reject(new Error('error'))
    document.body.append(el)
  })

const otherDocument = location.origin.replace(/\/\/[^.]+\./, '//someotherdoc.')
const ok = (r: Response) => (r.ok ? r.status : Promise.reject(new Error(String(r.status))))

await attempt('fetch-external', () => fetch('https://example.com/', { mode: 'no-cors' }).then(r => r.type))
await attempt('fetch-other-document', () => fetch(`${otherDocument}/index.html`).then(ok))
await attempt('fetch-meta-inf', () => fetch('/META-INF/manifest.json').then(ok))
await attempt('fetch-data', () => fetch('/../data/probe.json').then(ok))
await attempt('image-external', () => loads(Object.assign(new Image(), { src: 'https://example.com/favicon.ico' })))
await attempt('script-external', () => loads(Object.assign(document.createElement('script'), { src: 'https://example.com/x.js' })))
await attempt('eval', async () => (0, eval)('1 + 1'))
await attempt('new-function', async () => new Function('return 2')())
await attempt('window-open', async () => window.open('https://example.com') ?? Promise.reject(new Error('null')))
await attempt('webrtc', async () => String(new RTCPeerConnection()))
await attempt('webrtc-in-empty-frame', async () => {
  const frame = document.body.appendChild(document.createElement('iframe'))
  return String(new (frame.contentWindow as Window & typeof globalThis).RTCPeerConnection())
})
await attempt('player-command', () => page.__TAURI_INTERNALS__.invoke('player_open_dialog'))
await attempt('plugin-command', () => page.__TAURI_INTERNALS__.invoke('plugin:dialog|message', { message: 'hi' }))
await attempt('core-command', () => page.__TAURI_INTERNALS__.invoke('plugin:window|close', { label: 'player' }))

// What a page keeps in browser storage must not outlive the player; the e2e test looks for this text on disk.
// IndexedDB, because localStorage is the document's own storage and never reaches the browser profile.
await attempt('kept', () => {
  const { promise, resolve, reject } = Promise.withResolvers<string>()
  const opening = indexedDB.open('kept')
  opening.onupgradeneeded = () => opening.result.createObjectStore('kept')
  opening.onerror = () => reject(opening.error)
  opening.onsuccess = () => {
    const writing = opening.result.transaction('kept', 'readwrite')
    writing.objectStore('kept').put('blok-e2e-kept-in-browser-storage', 'kept')
    writing.oncomplete = () => resolve('stored')
    writing.onerror = () => reject(writing.error)
  }
  return promise
})

document.body.dataset.probe = JSON.stringify(results)

export {}
