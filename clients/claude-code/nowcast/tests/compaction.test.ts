// Each compaction of the main conversation, written to the state's
// `compaction`: from `session.compact` where it reaches the mod, otherwise
// from the anchor a drop of the context checks.

import type { On } from 'claude-code'
import { type Engine, expect, test } from 'claude-code/testing'
import { type World, world } from './world'

/**
 * The conversation beneath the mod: its rows, oldest first, and those a
 * ranged read still reads on from. `ranged` false is an engine without
 * ranged reads, whose rows carry no `uuid`. `veto` is the reason an
 * automatic compaction is vetoed, if one is.
 */
type Conversation = { rows: string[]; gone: Set<string>; ranged: boolean }

function engine(on: On, conversation: Conversation, veto?: string) {
  on('session.measure', (_, e) => ({ changed: e.changed }))
  on('session.compact', (_, e) => (veto !== undefined && e.trigger === 'auto' ? { skip: veto } : { messages: e.messages }))
  on('session.messages', (_, e) => {
    const row = (uuid: string) => ({
      role: 'user' as const,
      text: '',
      toolUses: [],
      ...(conversation.ranged ? { uuid } : {}),
    })
    if (e.after !== undefined) {
      if (conversation.gone.has(e.after) || !conversation.rows.includes(e.after)) {
        // The engine answers a row it cannot read on from, it does not refuse the call.
        return { value: { deny: `no row ${e.after}` } }
      }
      return { value: conversation.rows.slice(conversation.rows.indexOf(e.after) + 1).map(row) }
    }
    return { value: conversation.rows.slice(-(e.last ?? 4096)).map(row) }
  })
}

/** The compactions the mod wrote, in order. */
function compactions(on: On): unknown[] {
  const written: unknown[] = []
  on('state.set', { plugin: 'nowcast', key: 'compaction' }, (_, e, next) => {
    written.push(e.value)
    return next(e)
  })
  return written
}

/** A measure of the context at `tokens`. */
async function measure($: Engine, w: World, tokens: number) {
  await $.session.measure({ context: { tokens, window: 200000 }, rateLimits: [], changed: ['context'] } as never)
  await w.clock.settle()
}

/** What the engine does to the rows when it compacts: the old ones left behind, a summary and the kept ones after. */
function compact(conversation: Conversation, kept: string[]) {
  for (const uuid of conversation.rows) if (!kept.includes(uuid)) conversation.gone.add(uuid)
  conversation.rows.push(`summary-${conversation.rows.length}`, ...kept)
}

const MESSAGES = [{ role: 'user', text: 'Hi.', toolUses: [] }]
const AT = new Date(1_000_000).toISOString()

test('a compaction session.compact tells is written at once', async ($, on) => {
  const w = world(on)
  const conversation = { rows: ['a', 'b'], gone: new Set<string>(), ranged: true }
  engine(on, conversation)
  const written = compactions(on)

  await $.session.compact({ trigger: 'manual', messages: MESSAGES } as never)
  await w.clock.settle()

  expect(written).toEqual([{ conversation: 'session-1', at: AT }])
})

test("a subagent's compaction, a precompute and a vetoed one are not the conversation's", async ($, on) => {
  const w = world(on)
  engine(on, { rows: ['a'], gone: new Set(), ranged: true }, 'vetoed')
  const written = compactions(on)

  await $.session.compact({ trigger: 'manual', agentId: 'sub-1', messages: MESSAGES } as never)
  await $.session.compact({ trigger: 'precompute', messages: MESSAGES } as never)
  await $.session.compact({ trigger: 'auto', messages: MESSAGES } as never)
  await w.clock.settle()

  expect(written).toEqual([])
})

test('where session.compact does not reach the mod, a drop of the context finds the anchor gone', async ($, on) => {
  const w = world(on)
  const conversation = { rows: ['a', 'b', 'c'], gone: new Set<string>(), ranged: true }
  engine(on, conversation)
  const written = compactions(on)
  await measure($, w, 50_000)

  compact(conversation, ['c'])
  await measure($, w, 20_000)
  expect(written).toEqual([{ conversation: 'session-1', at: AT }])

  // The new anchor is the oldest row the compaction kept: a later drop finds it.
  conversation.rows.push('d')
  await measure($, w, 10_000)
  expect(written).toHaveLength(1)
  compact(conversation, ['d'])
  await measure($, w, 5_000)
  expect(written).toHaveLength(2)
})

test('a rewind drops the context and keeps the anchor: no compaction', async ($, on) => {
  const w = world(on)
  const conversation = { rows: ['a', 'b', 'c', 'd'], gone: new Set<string>(), ranged: true }
  engine(on, conversation)
  const written = compactions(on)
  await measure($, w, 50_000)

  conversation.rows.splice(2)
  await measure($, w, 30_000)

  expect(written).toEqual([])
})

test('a compaction that grows the context waits for a later drop', async ($, on) => {
  const w = world(on)
  const conversation = { rows: ['a', 'b'], gone: new Set<string>(), ranged: true }
  engine(on, conversation)
  const written = compactions(on)
  await measure($, w, 40_000)

  compact(conversation, ['b'])
  await measure($, w, 45_000)
  expect(written).toEqual([])

  await measure($, w, 44_000)
  expect(written).toHaveLength(1)
})

test('a compaction session.compact told is not written again by the drop that follows', async ($, on) => {
  const w = world(on)
  const conversation = { rows: ['a', 'b', 'c'], gone: new Set<string>(), ranged: true }
  engine(on, conversation)
  const written = compactions(on)
  await measure($, w, 50_000)

  compact(conversation, ['c'])
  await $.session.compact({ trigger: 'auto', messages: MESSAGES } as never)
  await w.clock.settle()
  await measure($, w, 20_000)

  expect(written).toHaveLength(1)
})

test('a compaction that lands after session.compact returns is not written again by the drop', async ($, on) => {
  const w = world(on)
  const conversation = { rows: ['a', 'b', 'c'], gone: new Set<string>(), ranged: true }
  engine(on, conversation)
  const written = compactions(on)
  await measure($, w, 50_000)

  // The engine installs what the hooks returned only once they have all returned.
  await $.session.compact({ trigger: 'auto', messages: MESSAGES } as never)
  await w.clock.settle()
  compact(conversation, ['c'])
  await measure($, w, 20_000)

  expect(written).toHaveLength(1)
})

test('an engine without ranged reads leaves the drop unread', async ($, on) => {
  const w = world(on)
  const conversation = { rows: ['a', 'b'], gone: new Set<string>(), ranged: false }
  engine(on, conversation)
  const written = compactions(on)
  await measure($, w, 50_000)

  compact(conversation, [])
  await measure($, w, 10_000)

  expect(written).toEqual([])
})
