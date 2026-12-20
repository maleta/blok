// Minimal W3C WebDriver client for tauri-driver (http://127.0.0.1:4444).

const ELEMENT = 'element-6066-11e4-a52e-4f735466cecf'
const BASE = process.env.WEBDRIVER_URL ?? 'http://127.0.0.1:4444'

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(`${BASE}${path}`, {
    method,
    headers: { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  const json = (await res.json()) as { value: T & { error?: string; message?: string } }
  if (!res.ok) throw new Error(`${method} ${path}: ${json.value?.error} ${json.value?.message}`)
  return json.value
}

export class Session {
  /** Windows that were open before the documents under test; never a target of `switchToTitle`. */
  private readonly ignored = new Set<string>()

  private constructor(readonly id: string) {}

  /** Starts the player with `args` (document paths) and leaves the session on the first window they open. */
  static async start(application: string, args: string[]): Promise<Session> {
    // A player started by msedgedriver does not receive file arguments, so on Windows the files go to the
    // running player through a second launch, as a double-click does.
    const handOff = process.platform === 'win32' && args.length > 0
    const value = await call<{ sessionId: string }>('POST', '/session', {
      capabilities: { alwaysMatch: { 'tauri:options': { application, args: handOff ? [] : args } } },
    })
    const session = new Session(value.sessionId)
    if (handOff) await session.openBySecondLaunch(application, args)
    return session
  }

  private async openBySecondLaunch(application: string, args: string[]): Promise<void> {
    for (const handle of await this.windows()) this.ignored.add(handle)
    await Bun.spawn([application, ...args]).exited
    const deadline = Date.now() + 15000
    while (Date.now() < deadline) {
      const opened = (await this.windows()).find(handle => !this.ignored.has(handle))
      if (opened) return this.switchTo(opened)
      await Bun.sleep(150)
    }
    throw new Error(`the player opened no window for ${args.join(' ')}`)
  }

  private path(rest: string): string {
    return `/session/${this.id}${rest}`
  }

  async run<T>(script: string, ...args: unknown[]): Promise<T> {
    return call<T>('POST', this.path('/execute/sync'), { script, args })
  }

  /** Polls `script` until it returns a truthy value. */
  async waitFor<T>(script: string, timeoutMs = 15000): Promise<T> {
    const deadline = Date.now() + timeoutMs
    for (;;) {
      try {
        const value = await this.run<T>(script)
        if (value) return value
      } catch (err) {
        if (Date.now() > deadline) throw err
      }
      if (Date.now() > deadline) throw new Error(`timed out waiting for: ${script}\n${await this.describePage()}`)
      await Bun.sleep(150)
    }
  }

  /** Where the current window is and what it shows, for failure messages. */
  private async describePage(): Promise<string> {
    const script = "return [location.href, document.title, document.readyState, (document.body?.innerText ?? '').slice(0, 400)].join(' | ')"
    return this.run<string>(script).catch((err: Error) => `page unavailable: ${err.message}`)
  }

  async find(css: string): Promise<string> {
    const value = await call<Record<string, string>>('POST', this.path('/element'), { using: 'css selector', value: css })
    return value[ELEMENT]!
  }

  async click(css: string): Promise<void> {
    await call('POST', this.path(`/element/${await this.find(css)}/click`), {})
  }

  /** Clicks a control that closes its own window; the window may be gone before the driver answers. */
  async clickToClose(css: string): Promise<void> {
    await call('POST', this.path(`/element/${await this.find(css)}/click`), {}).catch((err: Error) => {
      if (!err.message.includes('no such window')) throw err
    })
  }

  async type(css: string, text: string): Promise<void> {
    await call('POST', this.path(`/element/${await this.find(css)}/value`), { text })
  }

  async windows(): Promise<string[]> {
    return call<string[]>('GET', this.path('/window/handles'))
  }

  async switchTo(handle: string): Promise<void> {
    await call('POST', this.path('/window'), { handle })
  }

  /** Switches to the first window whose title contains `text`. Windows that close meanwhile (a finished prompt) are skipped. */
  async switchToTitle(text: string, timeoutMs = 15000): Promise<void> {
    const deadline = Date.now() + timeoutMs
    while (Date.now() < deadline) {
      for (const handle of await this.windows()) {
        if (this.ignored.has(handle)) continue
        try {
          await this.switchTo(handle)
          if ((await call<string>('GET', this.path('/title'))).includes(text)) return
        } catch {
          continue
        }
      }
      await Bun.sleep(200)
    }
    throw new Error(`no window titled like "${text}"`)
  }

  async end(): Promise<void> {
    await call('DELETE', this.path('')).catch(() => {})
  }
}
