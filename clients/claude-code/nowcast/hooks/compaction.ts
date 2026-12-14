// Each compaction of the main conversation, written to the state's
// `compaction` (`NowcastCompaction`) for other mods to follow.
//
// `session.compact` says it where it reaches this mod. On an organization's
// account it does not: a managed mod seated outermost sends it past every
// user mod, as it does the compaction's rows in `session.append`. So this mod
// also keeps an anchor, the oldest row of the conversation that a ranged read
// still reads on from (`$.session.messages({ after })`). A compaction leaves
// that row behind and the read is denied; a rewind removes the newest rows and
// keeps it. A rewind to the very start removes it too, and counts as one: the
// context is empty then. A summary of the rows after a chosen one ("Summarize
// from here" in the rewind menu) keeps the oldest rows, and goes unseen.
//
// The anchor is checked when a `session.measure` shows the context smaller
// than the last one: each check reads every row since the anchor. A
// compaction that leaves the context as large or larger (a short
// conversation, whose summary outweighs it) goes unseen until a later drop
// finds the anchor gone. An engine without ranged reads (before 2.1.346)
// gives no anchor: only `session.compact` tells. Without an anchor (none
// found yet, or the last one left behind), a drop only looks for one: a
// compaction before it is found goes unseen.

import type { EngineInterface, SessionCompactInput, SessionCompactResult, SessionMeasureInput } from 'claude-code'
import type { NowcastCompaction } from '../types'
import { write } from './flows'

type $ = EngineInterface

const COMPACTION = { plugin: 'nowcast', key: 'compaction' } as const
/** The most rows one read returns. */
const ROWS = 4096

/** The conversation watched, and what is known of it. */
type Watched = {
  id: string
  /** The oldest row a ranged read reads on from; undefined until found. */
  anchor?: string
  /** The context's size at the last measure, in tokens. */
  context?: number
}

let watched: Watched | undefined
/** The engine gives no ranged reads: nothing to anchor. */
let unranged = false
/** The checks, one at a time, in order. */
let queue: Promise<void> = Promise.resolve()

/**
 * A `session.compact` that stood, as `measures.ts` sees it (one hook per
 * event): the main conversation's is written, and the anchor found again at
 * the next measure. The engine installs the compaction only once every hook
 * has returned: an anchor read now could be a row it is about to leave behind.
 */
export function compacted($: $, e: SessionCompactInput, result: SessionCompactResult): void {
  if (e.agentId !== undefined || e.trigger === 'precompute' || result.skip !== undefined) return
  run($, async w => {
    await report($, w)
    w.anchor = undefined
  })
}

/**
 * A `session.measure`, as `measures.ts` sees it: a context smaller than the
 * last one checks the anchor; the first measure finds it.
 */
export function measuredContext($: $, e: SessionMeasureInput): void {
  const tokens = e.context.tokens
  if (!e.changed.includes('context') || tokens === undefined) return
  run($, async w => {
    const dropped = w.context !== undefined && tokens < w.context
    if (w.anchor === undefined) {
      w.anchor = await oldest($)
    } else if (dropped && !(await anchors($, w.anchor))) {
      // Forgotten first: a failed read below must not report it again.
      w.anchor = undefined
      await report($, w)
      w.anchor = await oldest($)
    }
    // Kept only once checked: a check that failed is made again at the next measure.
    w.context = tokens
  })
}

/** Runs `work` on the conversation in progress, after the checks before it. */
function run($: $, work: (w: Watched) => Promise<void>): void {
  queue = queue
    .then(async () => {
      const id = await $.session.id()
      if (watched?.id !== id) watched = { id }
      await work(watched)
    })
    .catch(error => {
      $.ui.log(`nowcast: cannot watch for compactions: ${error instanceof Error ? error.message : String(error)}`, {
        to: 'debug',
      })
    })
}

async function report($: $, w: Watched): Promise<void> {
  const compaction: NowcastCompaction = { conversation: w.id, at: new Date(await $.clock.now()).toISOString() }
  await write($, () => $.state.set(COMPACTION, compaction), 'compaction')
}

/** Whether a ranged read still reads on from the row `uuid`. */
async function anchors($: $, uuid: string): Promise<boolean> {
  return !('deny' in (await $.session.messages({ after: uuid })))
}

/**
 * The oldest row a ranged read reads on from; undefined in an empty
 * conversation, or on an engine without ranged reads. The rows a compaction
 * left behind come first in a read, and refuse it: the first that does not
 * is found by halves.
 */
async function oldest($: $): Promise<string | undefined> {
  if (unranged) return undefined
  const rows = await $.session.messages({ last: ROWS })
  if ('deny' in rows || rows.length === 0) return undefined
  const uuids = rows.map(row => row.uuid)
  if (uuids.some(uuid => uuid === undefined)) {
    unranged = true
    return undefined
  }
  const ids = uuids as string[]
  // No compaction yet: the first row, in one read.
  if (await anchors($, ids[0] as string)) return ids[0]
  let low = 1
  let high = ids.length - 1
  if (low > high || !(await anchors($, ids[high] as string))) return undefined
  while (low < high) {
    const middle = Math.floor((low + high) / 2)
    if (await anchors($, ids[middle] as string)) high = middle
    else low = middle + 1
  }
  return ids[low]
}
