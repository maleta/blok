// No bundler in the page: BlokJS loads as a plain script, app.ts compiles to one file.
import { cpSync, mkdirSync, rmSync } from 'node:fs'

rmSync('blok/app', { recursive: true, force: true })
mkdirSync('blok/app/vendor', { recursive: true })
const build = await Bun.build({ entrypoints: ['src/app.ts'], outdir: 'blok/app', target: 'browser', format: 'iife', minify: true })
if (!build.success) throw new AggregateError(build.logs, 'build failed')
cpSync('src/index.html', 'blok/app/index.html')
cpSync('../full.css', 'blok/app/full.css')
cpSync('node_modules/@maleta/blokjs/dist/blokjs.min.js', 'blok/app/vendor/blokjs.min.js')
