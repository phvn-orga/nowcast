// End to end, on the Claude Code binary the package pins: a `/clear` typed in
// a headless session moves the nowcast mod's stream to the new conversation.
// `claude plugin test` cannot raise `session.load`, whose `{ id }` only the
// engine answers; a headless `/clear` needs no account and no model call.
//
// A fake `nowcast` on PATH writes down each command it is run with. With no
// service to reach, the mod still starts `nowcast watch` for the session it
// follows: the test reads which sessions those were. Linux only: the fake is
// a shell script.

import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

/** How long the mod has to start each `watch`. */
const WAIT_MS = 20_000

const dir = mkdtempSync(join(tmpdir(), 'nowcast-e2e-'))
const log = join(dir, 'nowcast.log')
writeFileSync(log, '')
writeFileSync(
  join(dir, 'nowcast'),
  `#!/bin/sh\necho "$*" >> '${log}'\ncase "$*" in *' watch'*) exec sleep 60 ;; esac\nexit 1\n`,
)
chmodSync(join(dir, 'nowcast'), 0o755)

try {
  const session = headless({
    ...process.env,
    PATH: `${dir}:${process.env.PATH}`,
    CLAUDE_CONFIG_DIR: join(dir, 'config'),
    NOWCAST_SOCKET: join(dir, 'none.sock'),
  })
  const [first] = await watched(1)
  session.type('/clear')
  const [, second] = await watched(2)
  const out = await session.end()

  // The session the engine is on after the `/clear`, as its last report names it.
  const ids = out.match(/"session_id":"[^"]+"/g)?.map(found => found.slice('"session_id":"'.length, -1)) ?? []
  assert.notEqual(second, first)
  assert.equal(second, ids.at(-1))
  console.log('a /clear moves the stream to the new conversation')
} finally {
  rmSync(dir, { recursive: true, force: true })
}

/** The sessions `nowcast watch` was started for, once there are `count`. */
async function watched(count) {
  for (const started = Date.now(); Date.now() - started < WAIT_MS; ) {
    const sessions = readFileSync(log, 'utf8')
      .split('\n')
      .map(line => /^--json --session (\S+) watch/.exec(line)?.[1])
      .filter(session => session !== undefined)
    if (sessions.length >= count) return sessions
    await new Promise(resolve => setTimeout(resolve, 100))
  }
  throw new Error(`fewer than ${count} watch started: ${readFileSync(log, 'utf8')}`)
}

/** A headless session with the mod: type a line, end it for its stdout. */
function headless(env) {
  const child = spawn(
    'claude -p --input-format stream-json --output-format stream-json --verbose --plugin-dir nowcast',
    { shell: true, env, stdio: ['pipe', 'pipe', 'inherit'] },
  )
  let out = ''
  child.stdout.on('data', chunk => (out += chunk))
  const closed = new Promise((resolve, reject) => {
    child.on('error', reject)
    child.on('close', () => resolve(out))
  })
  return {
    type: text => child.stdin.write(`${JSON.stringify({ type: 'user', message: { role: 'user', content: text } })}\n`),
    end: () => (child.stdin.end(), closed),
  }
}
