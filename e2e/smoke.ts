// Starts the real player without a WebDriver and checks from outside that it stays up, shows a document and
// saves into the file. macOS has no WebDriver for the player, so this is its only end-to-end check.
// Run after `cargo build -p blok-player -p blok-cli`: bun e2e/smoke.ts
import { $ } from 'bun'
import { join } from 'node:path'
import { BLOK, PLAYER, readSlice, waitForPlayerExit, work } from './helpers'

const file = join(work, 'smoke.blok')
await $`${BLOK} pack ${join(import.meta.dir, 'fixtures', 'smoke')} -o ${file}`.quiet()

function fail(message: string): never {
  console.error(`smoke: ${message}`)
  process.exit(1)
}

/** Runs the player with `args` until `done` holds, then for `settle` ms more; it must stay alive throughout. */
async function run(args: string[], done: () => Promise<boolean>, what: string, settle = 3000): Promise<void> {
  if (!(await waitForPlayerExit())) fail('a player from an earlier step is still running')
  const player = Bun.spawn([PLAYER, ...args], { stdout: 'inherit', stderr: 'inherit' })
  const alive = () => player.exitCode === null && player.signalCode === null
  const deadline = Date.now() + 90000
  while (!(await done())) {
    if (!alive()) fail(`the player ended before ${what} (exit ${player.exitCode}, signal ${player.signalCode})`)
    if (Date.now() > deadline) fail(`timed out waiting for ${what}`)
    await Bun.sleep(250)
  }
  await Bun.sleep(settle)
  if (!alive()) fail(`the player ended after ${what} (exit ${player.exitCode}, signal ${player.signalCode})`)
  player.kill()
  await player.exited
  console.log(`smoke: ok, ${what}`)
}

const opens = async (): Promise<number> => Number((await readSlice<{ opens?: string } | null>(file, 'storage'))?.opens ?? 0)

await run([file], async () => (await opens()) === 1, 'the first opening saved into the file')
await run([file], async () => (await opens()) === 2, 'the second opening found the saved state')
const started = Date.now()
await run([], async () => Date.now() - started > 6000, 'the start window stayed up without a document', 0)
