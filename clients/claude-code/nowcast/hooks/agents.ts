// The session's agents, sent with its measures (`measures.ts`) and described
// in `05-brique-claude-code.md` on the design branch ("Les agents de la
// session"). Who they are and where their loop stands come from
// `$.agent.list()` at each send: its subagents and teammates, a workflow's
// agents and the engine's own forks left out. What their requests showed
// comes from `turn.step`, their end from `turn.complete`; a reload of the mod
// forgets both until the agent's next request.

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
  status: string
  started_at: string | null
  ended_at: string | null
}

/** What this mod saw of an agent's loop. */
type Seen = {
  model?: string
  effort?: string | number
  context?: number
  startedAt?: string
  /** The end of its last turn, whatever its status says now. */
  endedAt?: string
}

/** The statuses of a loop that ended; a message may yet resume it. */
const ENDED = new Set(['completed', 'failed', 'killed'])

const seen = new Map<string, Seen>()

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
  return listed.map(agent => {
    const own = seen.get(agent.id) ?? {}
    return {
      id: agent.id,
      parent: agent.parentId ?? 'main',
      type: agent.type,
      teammate: agent.teammateId ?? null,
      model: own.model ?? null,
      effort: own.effort ?? null,
      context: own.context ?? null,
      status: agent.status,
      started_at: own.startedAt ?? null,
      ended_at: ENDED.has(agent.status) ? (own.endedAt ?? null) : null,
    }
  })
}
