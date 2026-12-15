// The session's transcripts, read through the file system where the engine
// says the main thread's lies (`$.session.info().transcriptPath`), its
// subagents' under `<id>/subagents/` beside it, on any system. A read takes
// at most 4 MiB: a larger file is read in pieces, and a character a piece's
// edge cuts comes back as U+FFFD, which leaves a JSON line valid.

import type { EngineInterface } from 'claude-code'

type $ = EngineInterface

/** The most bytes one `$.fs.read` returns. */
const PIECE = 4 * 1024 * 1024
const SUFFIX = '.jsonl'

/**
 * The text of the session `id`'s transcripts: the main thread's, then the line
 * `separator`, then its subagents'. Undefined when the engine names no
 * transcript of that session; a file that cannot be read is left out.
 */
export async function transcripts($: $, id: string, separator: string): Promise<string | undefined> {
  const main = await mainTranscript($, id)
  if (main === undefined) return undefined
  const sep = main.includes('\\') ? '\\' : '/'
  const under = `${main.slice(0, -SUFFIX.length)}${sep}subagents`
  const entries = await $.fs.list(under).catch(() => [])
  const names = entries.filter(entry => entry.name.endsWith(SUFFIX)).map(entry => entry.name)
  const texts = await Promise.all([main, ...names.sort().map(name => `${under}${sep}${name}`)].map(file => whole($, file)))
  return `${texts[0]}\n${separator}\n${texts.slice(1).join('')}`
}

/** The main thread's transcript, when the session the engine is on is `id` and keeps one. */
async function mainTranscript($: $, id: string): Promise<string | undefined> {
  const { transcriptPath } = await $.session.info()
  return transcriptPath.endsWith(`${id}${SUFFIX}`) ? transcriptPath : undefined
}

/** A file's text, read in pieces; empty when it cannot be read. */
async function whole($: $, file: string): Promise<string> {
  try {
    const { size } = await $.fs.stat(file)
    const pieces: string[] = []
    for (let offset = 0; offset < size; offset += PIECE) {
      pieces.push(await $.fs.read(file, { offset, length: Math.min(PIECE, size - offset) }))
    }
    return pieces.join('')
  } catch {
    return ''
  }
}
