// What both full examples show. Only the state and the view differ between them.

export interface Task {
  id: string
  title: string
  priority: 'low' | 'normal' | 'high'
  done: boolean
}

export interface Topic {
  id: string
  title: string
  text: string[]
  steps?: string[]
  code?: string
}

export const topics: Topic[] = [
  {
    id: 'save',
    title: 'localStorage',
    text: [
      'An existing web app that keeps its data in localStorage works as a document, with no Blok code. Tools such as the persist plugins of Pinia and zustand work as they are.',
      'In a document, localStorage is not the one of the browser. Blok Player puts its own implementation in its place, with the same calls: getItem, setItem, removeItem, clear and the rest. The page does not notice the difference.',
      'This implementation keeps the data in the .blok file, together with the page, and saves it a moment after each change. There is no Save button, no server and no account.',
      'localStorage holds about 5 million characters. The player does not keep sessionStorage and IndexedDB.',
      'Add a task, close the window and open the file again.',
    ],
  },
  {
    id: 'data',
    title: 'What the file holds',
    text: [
      'The first tasks and the note came from data/storage.json, the starting data of this document.',
      'The tasks are in the file as structure and the note as text, so other programs can read both.',
    ],
  },
  {
    id: 'schema',
    title: 'Rules for the data',
    text: [
      'schema/storage.json is a JSON Schema. Blok Player checks every write against it, from the page and from other programs. A write that breaks a rule does not reach the file.',
      'The schema of this document knows two items: tasks and note. The button writes a third item and removes it again. Blok Player refuses the write and tells you, once while the document is open.',
    ],
  },
  {
    id: 'copies',
    title: 'Copies',
    text: [
      'A copy of the file is a document of its own. Copy the file, or use File > Save As, and each copy keeps its own data from then on.',
      'When another program changed the file while it was open, Blok Player does not overwrite it. Save As keeps your version in another file.',
    ],
  },
  {
    id: 'encryption',
    title: 'Encryption',
    text: [
      'Use File > Set Passphrase to encrypt the data. From then on the document opens only with the passphrase. You type it in a window of Blok Player, never in a page.',
      'The page, the document name and the schemas stay readable. While the passphrase is secret, nobody can change them unnoticed. A lost passphrase means lost data.',
      'The author chooses "off", "optional" or "required" in blok.json. This document has "optional".',
    ],
    code: 'blok pack blok --encrypt required',
  },
  {
    id: 'outside',
    title: 'Assistants and other programs',
    text: [
      'An assistant can read and change this document, but only through Blok Player and only after you approve the request.',
      'blok.json names what is open to other programs. Here they can read and change storage, the data of this page. They can also read guide, a second part of the data that the page itself cannot reach. It tells an assistant what the tasks mean.',
    ],
    steps: [
      'Turn on File > Outside Access.',
      'Connect the assistant. The command below does it for Claude Code.',
      'Ask the assistant to add a task to this document.',
      'Approve the request in Blok Player. The page loads again and shows the new task.',
    ],
    code: 'claude mcp add blok -- blok mcp',
  },
  {
    id: 'network',
    title: 'Network',
    text: [
      'A document has no network. The author can name the https addresses that a page may contact, and Blok Player asks you about them each time you open the document.',
      'This document names one address: https://api.open-meteo.com. The button works only if you chose Allow.',
    ],
  },
  {
    id: 'sandbox',
    title: 'What the page cannot do',
    text: [
      'A document can come from anyone, so Blok Player treats its page as untrusted code. The page reaches its own files, its own data and the addresses that you allowed.',
      'The button makes the page try to leave its sandbox. In a normal browser most of these attempts succeed.',
    ],
  },
  {
    id: 'make',
    title: 'Make your own',
    text: [
      'A simple document needs none of these settings. Build any web page and pack the output folder: blok pack dist.',
      'This document uses every setting, so it has a source folder:',
    ],
    code: [
      'blok/blok.json     name, encryption, outside access, network',
      'blok/schema/       rules for each part of the data',
      'blok/data/         starting data',
      'blok/app/          the built page',
    ].join('\n'),
  },
]

export const commands = [
  { name: 'blok init', text: 'makes a small working source folder' },
  { name: 'blok dev', text: 'packs a folder, opens it in Blok Player, and again after every change' },
  { name: 'blok pack', text: 'writes the .blok file' },
  { name: 'blok info', text: 'shows the name, the settings and the parts of the data' },
  { name: 'blok read', text: 'prints one part of the data as JSON' },
  { name: 'blok seal', text: 'seals an encrypted document from an earlier version' },
  { name: 'blok status', text: 'lists the documents that are open in Blok Player' },
  { name: 'blok unlock', text: 'asks Blok Player to unlock a document' },
  { name: 'blok lock', text: 'closes a document and ends outside access to it' },
  { name: 'blok mcp', text: 'connects an assistant to Blok Player' },
]

export const newId = (): string => crypto.randomUUID?.() ?? `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`

/** The items of localStorage as JSON, close to what `blok read <file> storage` prints. */
export function fileItems(): string {
  const structure = (text: string): unknown => {
    try {
      return JSON.parse(text)
    } catch {
      return text
    }
  }
  return JSON.stringify(Object.fromEntries(Object.entries(localStorage).map(([key, text]) => [key, structure(text)])), null, 2)
}

/** Writes an item that schema/storage.json does not know, then removes it so that later writes pass. */
export function tryRefusedWrite(): void {
  localStorage.setItem('unknown', 'x')
  setTimeout(() => localStorage.removeItem('unknown'))
}

/** The temperature in Belgrade now, or why there is none. */
export async function temperature(): Promise<string> {
  try {
    const response = await fetch('https://api.open-meteo.com/v1/forecast?latitude=44.82&longitude=20.46&current=temperature_2m')
    if (!response.ok) return `The service answered with status ${response.status}.`
    const { current } = (await response.json()) as { current: { temperature_2m: number } }
    return `${current.temperature_2m} °C in Belgrade now.`
  } catch {
    return 'No connection. Open the document again and choose Allow.'
  }
}

export interface Attempt {
  name: string
  result: 'blocked' | 'allowed'
}

const attempts: Record<string, () => unknown> = {
  'Contact an address that you did not allow': () => fetch('https://example.com/', { mode: 'no-cors' }),
  'Run text as code': () => (0, eval)('1 + 1'),
  'Open a new window': () => window.open('https://example.com/') ?? Promise.reject(new Error('no window')),
  'Connect to another computer with WebRTC': () => new RTCPeerConnection(),
  'Read the settings inside the file': () => fetch('/META-INF/manifest.json').then(r => r.ok || Promise.reject(new Error(String(r.status)))),
}

export function runAttempts(): Promise<Attempt[]> {
  return Promise.all(
    Object.entries(attempts).map(async ([name, attempt]): Promise<Attempt> => {
      try {
        await attempt()
        return { name, result: 'allowed' }
      } catch {
        return { name, result: 'blocked' }
      }
    }),
  )
}
