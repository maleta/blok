declare global {
  interface Window {
    __TAURI_INTERNALS__: { invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> }
  }
}

export function invoke<T = void>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  return window.__TAURI_INTERNALS__.invoke<T>(cmd, args)
}
