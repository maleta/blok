// No bundler in the page: BlokJS loads as a plain script, app.ts compiles to one file.
import { cpSync, mkdirSync, rmSync } from 'node:fs'

rmSync('dist', { recursive: true, force: true })
mkdirSync('dist/vendor', { recursive: true })
const build = await Bun.build({ entrypoints: ['src/app.ts'], outdir: 'dist', target: 'browser', format: 'iife', minify: true })
if (!build.success) throw new AggregateError(build.logs, 'build failed')
cpSync('src/index.html', 'dist/index.html')
cpSync('../todo.css', 'dist/todo.css')
cpSync('node_modules/@maleta/blokjs/dist/blokjs.min.js', 'dist/vendor/blokjs.min.js')
