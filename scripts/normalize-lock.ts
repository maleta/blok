// Drops registry hosts from bun.lock so installs use whatever registry is configured (a mirror, or npmjs in CI).
const path = new URL('../bun.lock', import.meta.url)
const lock = await Bun.file(path).text()
const normalized = lock.replace(/"https?:\/\/[^"]+\/-\/[^"]+\.tgz"/g, '""')
await Bun.write(path, normalized)
console.log(normalized === lock ? 'bun.lock already normalized' : 'bun.lock normalized')
