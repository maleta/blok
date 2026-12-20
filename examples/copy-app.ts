// Replaces ./blok/app with a framework's build output folder.
import { cpSync, rmSync } from 'node:fs'

const from = process.argv[2]
if (!from) throw new Error('usage: bun copy-app.ts <build output folder>')
rmSync('blok/app', { recursive: true, force: true })
cpSync(from, 'blok/app', { recursive: true })
