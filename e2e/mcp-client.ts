// Minimal MCP client over stdio, enough to drive `blok mcp` as an assistant would.
import type { Subprocess } from 'bun'

interface ToolResult {
  content: Array<{ type: string; text?: string }>
  isError?: boolean
}

export class McpClient {
  private nextId = 1
  private readonly waiting = new Map<number, { resolve: (value: unknown) => void; reject: (err: Error) => void }>()

  private constructor(private readonly proc: Subprocess<'pipe', 'pipe', 'inherit'>) {
    void this.readLoop()
  }

  static async start(command: string[], env: Record<string, string | undefined> = process.env): Promise<McpClient> {
    const client = new McpClient(Bun.spawn(command, { stdin: 'pipe', stdout: 'pipe', stderr: 'inherit', env }))
    await client.request('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'blok-e2e', version: '0' } })
    client.send({ jsonrpc: '2.0', method: 'notifications/initialized' })
    return client
  }

  request(method: string, params: unknown): Promise<unknown> {
    const id = this.nextId++
    const reply = new Promise((resolve, reject) => this.waiting.set(id, { resolve, reject }))
    this.send({ jsonrpc: '2.0', id, method, params })
    return reply
  }

  /** Calls a tool; the first text block is parsed as JSON when the call succeeds. */
  async call(name: string, args: Record<string, unknown> = {}): Promise<{ ok: boolean; value: unknown; text: string }> {
    const result = (await this.request('tools/call', { name, arguments: args })) as ToolResult
    const text = result.content.find(c => c.type === 'text')?.text ?? ''
    return result.isError ? { ok: false, value: undefined, text } : { ok: true, value: JSON.parse(text), text }
  }

  async close(): Promise<void> {
    void this.proc.stdin.end()
    await this.proc.exited
  }

  private send(message: unknown): void {
    void this.proc.stdin.write(`${JSON.stringify(message)}\n`)
  }

  private async readLoop(): Promise<void> {
    let buffer = ''
    const decoder = new TextDecoder()
    for await (const chunk of this.proc.stdout) {
      buffer += decoder.decode(chunk, { stream: true })
      let newline: number
      while ((newline = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, newline).trim()
        buffer = buffer.slice(newline + 1)
        if (!line) continue
        const message = JSON.parse(line) as { id?: number; result?: unknown; error?: { message: string } }
        const waiter = message.id === undefined ? undefined : this.waiting.get(message.id)
        if (!waiter) continue
        this.waiting.delete(message.id!)
        if (message.error) waiter.reject(new Error(message.error.message))
        else waiter.resolve(message.result)
      }
    }
    for (const waiter of this.waiting.values()) waiter.reject(new Error('blok mcp exited'))
  }
}
