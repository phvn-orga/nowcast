// The session's agents, sent with its measures (`measures.ts`) and described
// in `05-brique-claude-code.md` on the design branch ("Les agents de la
// session"). Who they are and where their loop stands come from
// `$.agent.list()` at each send: its subagents and teammates, a workflow's
// agents and the engine's own forks left out. What their requests showed
// comes from `turn.step`, their end from `turn.complete`; a reload of the mod
// forgets both until the agent's next request. The window of the model that
// answered comes from the engine when it is the model it holds for the agent,
// else from the Anthropic Models API.

import type { EngineInterface, TurnStepInput, TurnStepResult } from 'claude-code'

type $ = EngineInterface

/** An agent as the measures send it. */
export type Agent = {
  id: string
  parent: string
  type: string
  teammate: string | null
  model: string | null
  effort: string | number | null
  context: number | null
  window: number | null
  status: string
  started_at: string | null
  ended_at: string | null
}

/** What this mod saw of an agent's loop. */
type Seen = {
  model?: string
  effort?: string | number
  context?: number
  /** The model that answered the request `context` was measured on. */
  answered?: string
  startedAt?: string
  /** The end of its last turn, whatever its status says now. */
  endedAt?: string
}

/** The statuses of a loop that ended; a message may yet resume it. */
const ENDED = new Set(['completed', 'failed', 'killed'])

const seen = new Map<string, Seen>()

/** The Models API, which gives a model's context window. */
const MODELS = 'https://api.anthropic.com/v1/models/'
/** How long a send waits for the Models API. */
const MODELS_TIMEOUT_MS = 5_000

/** How long a failed lookup is kept before the Models API is asked again. */
const RETRY_MS = 10 * 60_000

/**
 * The windows the Models API gave, by model; a failed lookup is kept until
 * `retryAt`, so that a send does not wait on the API each time.
 */
const windows = new Map<string, { window: Promise<number | null>; retryAt?: number }>()

/**
 * The context window of `model` as the Models API gives it, asked once per
 * model; null without a first-party credential or when the API does not answer,
 * asked again `RETRY_MS` later.
 */
async function windowOf($: $, model: string): Promise<number | null> {
  const now = await $.clock.now()
  const known = windows.get(model)
  if (known !== undefined && (known.retryAt === undefined || now < known.retryAt)) return known.window
  const entry: { window: Promise<number | null>; retryAt?: number } = {
    window: lookup($, model).catch(() => null),
  }
  windows.set(model, entry)
  if ((await entry.window) === null) entry.retryAt = now + RETRY_MS
  return entry.window
}

/** A model's id without the variant suffix the engine may give it (`[1m]`). */
const bare = (model: string) => model.replace(/\[[^\]]*\]$/, '')

async function lookup($: $, model: string): Promise<number | null> {
  const auth = (await $.session.authorize())?.handle
  if (auth === undefined) return null
  const response = await $.http.fetch(MODELS + encodeURIComponent(model), {
    auth,
    headers: { 'anthropic-version': '2023-06-01' },
    timeoutMs: MODELS_TIMEOUT_MS,
  })
  if (!response.ok) return null
  const window = (JSON.parse(response.text) as { max_input_tokens?: unknown }).max_input_tokens
  return typeof window === 'number' ? window : null
}

/**
 * An agent's request went out at `at`: the first one dates its start, and
 * until a response comes, the agent shows the model it names and its effort.
 */
export function stepStarted(agentId: string, step: TurnStepInput, at: string): void {
  const agent = seen.get(agentId) ?? {}
  agent.startedAt ??= at
  agent.model ??= step.model
  agent.effort = step.effort
  seen.set(agentId, agent)
}

/**
 * An agent's request settled: its effort, and the model that answered with
 * the tokens it sent, when a response came; the model it named until one did.
 */
export function stepped(agentId: string, step: TurnStepInput, result: TurnStepResult): void {
  const agent = seen.get(agentId) ?? {}
  agent.effort = step.effort
  const usage = result.usage
  if (usage) {
    agent.model = usage.model
    agent.answered = usage.model
    agent.context = usage.input_tokens + usage.cache_read_input_tokens + usage.cache_creation_input_tokens
  } else {
    agent.model ??= step.model
  }
  seen.set(agentId, agent)
}

/** An agent's turn ended at `at`. */
export function turnEnded(agentId: string, at: string): void {
  const agent = seen.get(agentId) ?? {}
  agent.endedAt = at
  seen.set(agentId, agent)
}

/** The agents the engine lists now, with what this mod saw of each. */
export async function agents($: $): Promise<Agent[]> {
  const listed = await $.agent.list()
  const ids = new Set(listed.map(agent => agent.id))
  for (const id of seen.keys()) if (!ids.has(id)) seen.delete(id)
  return Promise.all(listed.map(async agent => {
    const own = seen.get(agent.id) ?? {}
    // The engine's window is that of the model it holds for the agent, which a
    // `turn.step` hook that rewrites the request's model does not move.
    let window: number | null = null
    if (own.answered !== undefined) {
      const held = agent.model === undefined ? undefined : bare(agent.model)
      window = held === bare(own.answered) ? (agent.contextWindowSize ?? null) : null
      window ??= await windowOf($, own.answered)
    }
    return {
      id: agent.id,
      parent: agent.parentId ?? 'main',
      type: agent.type,
      teammate: agent.teammateId ?? null,
      model: own.model ?? null,
      effort: own.effort ?? null,
      context: own.context ?? null,
      window,
      status: agent.status,
      started_at: own.startedAt ?? null,
      ended_at: ENDED.has(agent.status) ? (own.endedAt ?? null) : null,
    }
  }))
}
