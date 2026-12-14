// What the nowcast mod gives other mods: the `$.nowcast` noun, to subscribe,
// unsubscribe, ask for a refresh or read a flow's last value or history from
// the service, or close one of the session's worktrees, and its state
// (`$.state`, plugin `nowcast`), where every subscription and every flow the
// session receives lands. A mod using either lists `nowcast` under
// `dependencies` in its `plugin.json`.
//
// A consumer asks for a flow and reads its updates, nothing more: this mod
// keeps each subscription until it is unsubscribed, retries what the service
// refuses for now, takes again what the service forgot, and clears what an
// earlier subscription left. A consumer never retries, never filters a stale
// value and never calls the service itself.
//
// Any mod reads the state; only this mod writes it. A mod follows a value
// with a `state.set` hook matching `{ plugin: 'nowcast', key }`, and reads it
// with `$.state.get`. Keep such hooks short: they run inside this mod's write.
//
// The state belongs to the Claude Code session: after a `/clear` or a resume
// it starts empty, and this mod writes every subscription it keeps and the
// last value of every flow the session's process is subscribed to into it
// again.
//
// The conversation is the session id: a `/clear` makes a new one, a resume
// returns to the resumed one's. At the process's start, after a `/clear` or a
// resume, and at a turn that starts under another id, this mod enters it, the
// same way each time: it moves the subscriptions that follow the conversation,
// writes `conversation`, sends the session's measures, and reads again which
// worktree is active. A consumer that shows the conversation starts over on
// the `conversation` write; a reload of this mod is not an entry. A compaction
// is not one either: it writes `compaction`.

/**
 * One update of a flow: a CloudEvents event in JSON, as the service sends it
 * (contract section 3, "Le flux d'événements").
 */
export type NowcastEvent = {
  specversion: string
  /** Given by the service from one counter for every flow. */
  id: string
  /** `nowcast://bricks/<brick>`. */
  source: string
  /** The published type, for example `forge.pr/v1`. */
  type: string
  /** The flow id, `<brick>/<flow>`. */
  subject: string
  /** RFC 3339. */
  time: string
  dataschema: string
  /**
   * The brick's detail, the JSON it published. Typed `unknown`: a recursive
   * JSON type here makes the `state.set` hooks of other mods too deep to
   * type-check.
   */
  data: unknown
}

/**
 * What the session's stream said last about one flow. The member's `id` is
 * the flow id, as `POST /v1/subscriptions` answers it in `flow`.
 */
export type NowcastFlow = {
  /** The flow's last update; null until one arrives. */
  last: NowcastEvent | null
  /**
   * The brick's message from the last `flow-error`, cleared by the next
   * update. `last` stays: it is the last value the brick served.
   */
  error: string | null
  /**
   * The flow no longer exists (subscription deleted, brick removed). A later
   * subscription to the same flow brings it back with its next update.
   */
  ended: boolean
}

/**
 * One subscription this mod keeps, as the member `<mod>/<name>` of the
 * state's `subscriptions`: the mod that took it, and the name it gave.
 */
export type NowcastSubscription = {
  brick: string
  kind: string
  /** As sent to the service: for one that follows the conversation, its id filled in. */
  params: Readonly<Record<string, unknown>>
  /** The parameter the conversation's id fills, for one that follows it; absent otherwise. */
  conversation?: string
  /**
   * `active` while the service serves it; `retrying` while the service is
   * out of reach or refuses it for now, tried again after 1 s, doubled up to
   * 60 s, and at once when the stream comes back; `failed` when the service
   * refused it for good after it was kept (the brick removed, say), with no
   * attempt of its own: a `subscribe` with the same name and request tries
   * it again.
   */
  status: 'active' | 'retrying' | 'failed'
  /**
   * Why it is retrying or failed, as `NowcastFailure` says it, or `lost`
   * when the service no longer served it; null while active.
   */
  error: { code: string; message: string } | null
  /**
   * The flow id, the member of the state's `flows`; null until the service
   * first accepts the subscription.
   */
  flow: string | null
  /** The service's own id for it while active: this mod's bookkeeping. */
  service: string | null
}

/**
 * The stream this mod holds for the session. While `status` is `up`, the
 * service knows `session`: requests of any mod in this process are tied to it.
 */
export type NowcastStream = {
  /** The session id this mod declares to the service; null before the first. */
  session: string | null
  /**
   * `starting` until the service first answers; `up` while it answers; `down`
   * while the `nowcast` command has lost it and retries; `stopped` when the
   * command is not running (not installed, or exited), see `error`.
   */
  status: 'starting' | 'up' | 'down' | 'stopped'
  /** Why the stream is down or stopped; null while up. */
  error: string | null
}

/** The conversation this mod entered last: see the head of this file. */
export type NowcastConversation = {
  /** Claude Code's session id. */
  id: string
  /** When this mod entered it, RFC 3339. */
  since: string
}

/**
 * The last compaction of the main conversation, the state's `compaction`:
 * written once for each, a subscriber follows it with a `state.set` hook. A
 * rewind is not one, but a rewind to the very start counts: the context is
 * empty then.
 *
 * Seen at once where `session.compact` reaches this mod. Where it does not
 * (an organization's account), seen at the first measure that shows the
 * context smaller than the one before: a compaction that leaves it as large
 * or larger (a short conversation) waits for a later drop, and is missed
 * when the conversation ends first; a summary of the rows after a chosen one
 * ("Summarize from here") is missed, as is one that comes before the mod
 * found where to read from (the engine refused it for a moment). Never seen on an engine before 2.1.346
 * that `session.compact` does not reach.
 *
 * @example
 * on('state.set', { plugin: 'nowcast', key: 'compaction' }, async ($, e, next) => {
 *   const result = await next(e)
 *   forgetCount(e.value.conversation)
 *   return result
 * })
 */
export type NowcastCompaction = {
  /** The conversation compacted: Claude Code's session id. */
  conversation: string
  /** When this mod saw it, RFC 3339. */
  at: string
}

/**
 * A kind of model loop: the session's own (`main`), a subagent's, or the
 * agent of a workflow script's `agent()` (`workflow`).
 */
export type NowcastWriter = 'main' | 'subagent' | 'workflow'

/**
 * A worktree the session worked in: an `Edit` or `Write` that succeeded, or a
 * Bash call that ran, failed or not, in a directory of it (where it starts,
 * or where a `cd` or `git -C` takes it), of the main loop, a subagent or a
 * workflow's agent; or the session's directory moving into it. Read, Grep
 * and Glob do not count. `wrote` tells a worktree written in from one only
 * read in.
 */
export type NowcastWorktree = {
  /** The worktree's root, absolute. */
  path: string
  /** The common git directory, the same for every worktree of a repository. */
  repo: string
  /**
   * The branch checked out at the last work in it, or after a command of the
   * agent that may move it; null on a detached HEAD.
   */
  branch: string | null
  /**
   * The `origin` remote's URL as git has it; null without one. Not the forge
   * key's remote: see `forge`.
   */
  remote: string | null
  /** The last work in it, read or write, RFC 3339; the list's order. */
  seen_at: string
  /**
   * Whether the session wrote in it since the session started or since it
   * was last closed (`Nowcast.closeWorktree`): an `Edit` or `Write`, or a
   * Bash call that wrote there, and true from then on until it is closed. A
   * Bash call writes nowhere when Claude Code holds it read-only; otherwise
   * a classifier of its text tells where, and in doubt it wrote in every
   * directory it runs in. A write outside those directories is not seen (`wt
   * switch -c`, `ln` into another worktree). False for the session's
   * directory moving in. True on an entry an older mod wrote.
   *
   * Never the one the cap drops: past 16 entries, the one seen longest ago
   * leaves among those neither active nor written in, and the list grows
   * longer when none is left.
   */
  wrote: boolean
  /**
   * Whether the session's directory (`$.session.cwd()`) is in it: true for at
   * most one entry, none while that directory is in no git worktree. That
   * entry is never the one the cap drops (see `wrote`). The directory is read again after
   * EnterWorktree, ExitWorktree and Bash calls of the main loop, and at the
   * start and the end of each of its turns. False on an entry an older mod
   * wrote.
   *
   * @example
   * // The branch whose PR and CI to show; the other entries are side worktrees.
   * const shown = worktrees.find(worktree => worktree.active)
   */
  active: boolean
  /**
   * Where `git push` sends the branch, the key of the forge brick's `pr` and
   * `pipelines` flows; null on a detached HEAD or without a push remote. Read
   * again at each work in the worktree and after the agent runs a command
   * that may move the branch (`git switch`, `git push -u`...). Absent from an
   * entry an older mod wrote.
   *
   * While the forge brick is enabled, this mod subscribes to both flows of
   * the key under the names `worktree-pr:<path>` and
   * `worktree-pipelines:<path>`, takes them again when the key changes, and
   * drops them when the worktree leaves the list. Each subscription's `flow`
   * names the member of the state's `flows` to read.
   *
   * @example
   * const id = `nowcast/worktree-pr:${worktree.path}`
   * const { value: subscription } = await $.state.get({ plugin: 'nowcast', key: 'subscriptions', id })
   * const flow = subscription?.flow ?? null
   * const pr = flow === null ? undefined : (await $.state.get({ plugin: 'nowcast', key: 'flows', id: flow })).value
   */
  forge?: NowcastForgeKey | null
  /**
   * The kinds of loop that worked in it, in the order `main`, `subagent`,
   * `workflow`: whose `Edit` or `Write` succeeded or Bash call ran there, and
   * `main` when the session's directory moved into it. A loop is a workflow's when an
   * `agent.spawn` carrying `workflow` started its `agentId`, or when a
   * workflow's loop started it (`parentAgentId`); any other `agentId` is a
   * subagent's. Absent from an entry an older mod wrote, which
   * stays so at a later write.
   *
   * @example
   * // A worktree only a workflow's agents worked in: its pipelines are theirs.
   * const workflowOnly = worktree.writers?.every(writer => writer === 'workflow') === true
   */
  writers?: NowcastWriter[]
}

/** A branch on a forge, as the forge brick's `pr` and `pipelines` kinds take it. */
export type NowcastForgeKey = {
  /** The push remote's URL, as `git remote get-url --push` gives it. */
  remote: string
  /** The branch's name on that remote. */
  branch: string
}

/** What to read again on a forge, in neutral terms: see `Nowcast.refreshForge`. */
export type NowcastForgeRefresh = {
  /** A remote's URL. Takes precedence over `cwd`. */
  remote?: string
  /**
   * A directory whose push remote names the repository; relative, from the
   * session's directory. The session's directory when neither it nor
   * `remote` is given.
   */
  cwd?: string
  /** What to read again; all of them when absent. `issues` covers single issues too. */
  types?: Array<'pr' | 'pipelines' | 'issues'>
  /** The number of a PR or issue that changed. */
  number?: number
}

/**
 * Requests to the service, as `$.nowcast`. Each goes from this process, as
 * the stream does, so the service ties both to the same session.
 *
 * A request answers `{ ok: false }` rather than throwing. A request the
 * service refuses because no session is declared yet declares the current
 * one and is sent again.
 *
 * @example
 * const answer = await $.nowcast.subscribe({ name: 'pr', brick: 'forge', kind: 'pr', params: { remote, branch } })
 * if (answer.ok && answer.flow !== null) await $.nowcast.refresh({ flow: answer.flow })
 */
export type Nowcast = {
  /**
   * Keeps a subscription under `name`, until `unsubscribe` with that name.
   * Its id is `<mod>/<name>`, the calling mod's name first: the member of
   * the state's `subscriptions` that says where it stands.
   *
   * The same name with the same request answers the subscription in place;
   * with another request, it replaces it. A mod reloaded subscribes again
   * under the same names and finds its subscriptions; a `/clear` leaves them
   * as they are, but those that follow the conversation (`conversation`). A
   * name the mod no longer uses stays subscribed until the process ends.
   *
   * Only a request that can never succeed fails, and nothing is kept for it:
   * `unknown_brick` (a brick not enabled answers it too: enable it, then
   * reload the mod), `unknown_kind`, `invalid_params`, `invalid_request` (a
   * malformed body, or a `conversation` that is not a non-empty string, or
   * without `params` an object), or `invalid_name`.
   * Any other failure answers the subscription `retrying`. The flow's last
   * value, once the service gives it, is written to the state's `flows`.
   */
  subscribe(request: NowcastSubscribeRequest): Promise<NowcastSubscribed | NowcastFailure>
  /**
   * Ends the calling mod's subscription `name`; a name it does not hold
   * answers `ok` as well. A delete the service does not receive is sent
   * again each time the stream comes back.
   */
  unsubscribe(request: { name: string }): Promise<NowcastDone | NowcastFailure>
  /** `POST /v1/flows/{flow}/refresh`: the brick publishes again once it has read. */
  refresh(request: { flow: string }): Promise<NowcastDone | NowcastFailure>
  /**
   * `POST /v1/bricks/{brick}/refresh`: every live flow of the brick, or of
   * its subscription `kind`, whoever subscribed to it. For a mod that changed
   * a source others may follow. A brick that is not enabled answers
   * `unknown_brick`, a kind it does not declare `unknown_kind`; one without
   * flows answers `ok` and reads nothing.
   *
   * With `scope` instead of `kind`, the brick gets the scope and decides
   * which of its flows it touches. The scope must match the schema the brick
   * declares (`invalid_scope` otherwise); a brick that declares none answers
   * `scope_not_accepted`, and `kind` with `scope` `invalid_request`.
   */
  refreshBrick(request: {
    brick: string
    kind?: string
    scope?: Record<string, unknown>
  }): Promise<NowcastDone | NowcastFailure>
  /**
   * Asks the forge brick to read a repository again, for a mod that saw it
   * change (a refresh button, an action of its own). It answers once the
   * request went out, queued behind the refreshes of the agent's forge
   * actions, which this mod sends already. A repository not to be found
   * from `cwd` reads every flow of the types again; a service that takes no
   * scope gets the refresh by kind. A brick that is not enabled answers
   * `unknown_brick`, a malformed request `invalid_request`.
   *
   * @example
   * // The PR and CI shown for a worktree, after a click.
   * await $.nowcast.refreshForge({ cwd: worktree.path, types: ['pr', 'pipelines'] })
   * // An issue of another repository.
   * await $.nowcast.refreshForge({ remote: 'https://github.com/o/r', types: ['issues'], number: 52 })
   */
  refreshForge(request: NowcastForgeRefresh): Promise<NowcastDone | NowcastFailure>
  /**
   * Closes the worktree at `path`, an entry of the state's `worktrees`: its
   * `wrote` goes back to false until the session writes in it again. The
   * entry stays, `seen_at`, `active` and `writers` unchanged, as do the
   * forge subscriptions; the cap may now drop it. Answers once the list
   * holds the change. A path the list does not hold answers
   * `unknown_worktree`, one that is not a string `invalid_request`.
   *
   * The answer waits for this mod's write of `worktrees` in progress: a
   * `state.set` hook on that key that awaits it never returns, and holds
   * every later change of the list. Such a hook calls it without awaiting.
   *
   * @example
   * // A cross on a written-in worktree's line.
   * const answer = await $.nowcast.closeWorktree({ path: worktree.path })
   * if (!answer.ok) $.ui.log(answer.message, { to: 'debug' })
   */
  closeWorktree(request: { path: string }): Promise<NowcastDone | NowcastFailure>
  /**
   * `POST /v1/flows/{flow}/input`: sends `detail` to the flow's brick. The
   * flow's subscription kind must accept an input, and `detail` match the
   * type it accepts (`input_not_accepted`, `invalid_input` otherwise).
   */
  input(request: { flow: string; detail: unknown }): Promise<NowcastDone | NowcastFailure>
  /**
   * `GET /v1/flows/{flow}`, for a flow this process is subscribed to. Most
   * mods read the state instead, which follows the stream.
   */
  last(request: { flow: string }): Promise<NowcastLast | NowcastFailure>
  /**
   * `GET /v1/flows/{flow}?after=<id>`, for a flow this process is subscribed
   * to: the events the service keeps for it (its last 100) newer than
   * `after`, an event `id`. `'0'` reads them all. For a mod that subscribes to
   * a flow another session already follows, and wants what came before. The
   * state is left as is.
   */
  history(request: { flow: string; after: string }): Promise<NowcastHistory | NowcastFailure>
}

export type NowcastSubscribeRequest = {
  /** Names the subscription within the calling mod, `pr`. */
  name: string
  /** The brick's name, `forge`. */
  brick: string
  /** The subscription kind its declaration names, `pr`. */
  kind: string
  /** The subscription's content, checked against the kind's JSON Schema. */
  params: Readonly<Record<string, unknown>>
  /**
   * Names the parameter this mod fills with the conversation's id, for a
   * subscription that follows the conversation. Each entry into another one
   * moves it there under the same name: the previous flow's subscription is
   * ended first, and its `flow` reads null until the new one is active, so
   * that the previous flow's value never shows again. A reload subscribing
   * again with the same request finds it in place.
   *
   * @example
   * // The session this conversation is, whatever `/clear` or `/resume` changes.
   * await $.nowcast.subscribe({ name: 'session', brick: 'claude-code', kind: 'sessions', params: {}, conversation: 'id' })
   */
  conversation?: string
}

/** A subscription kept, where it stands when `subscribe` answers. */
export type NowcastSubscribed = Pick<NowcastSubscription, 'status' | 'error' | 'flow'> & {
  ok: true
  /** `<mod>/<name>`: the member of the state's `subscriptions`. */
  subscription: string
}

export type NowcastDone = { ok: true }

export type NowcastLast = {
  ok: true
  /** Null when the flow has published nothing yet. */
  last: NowcastEvent | null
}

export type NowcastHistory = {
  ok: true
  /**
   * Some events newer than `after` are gone: past the bound, or from before
   * the service last started.
   */
  gap: boolean
  /** Oldest first. */
  events: NowcastEvent[]
}

/** A request that did not succeed. */
export type NowcastFailure = {
  ok: false
  /** The service's HTTP status; null when it was not reached. */
  status: number | null
  /**
   * The contract's error code (`unknown_brick`, `invalid_params`,
   * `brick_unavailable`...), or one of this mod's: `unreachable` (no service
   * on the socket), `no_socket` (no socket path) and `unavailable` (the
   * nowcast mod did not answer), `invalid_name` (a subscription without a
   * name), `unknown_worktree` (a path the session's worktrees do not hold),
   * `service_too_old` (the installed service is older than this mod
   * accepts: nothing was sent).
   */
  code: string
  message: string
}

declare module 'claude-code' {
  interface EngineInterface {
    nowcast: Nowcast
  }

  interface PluginState {
    nowcast: {
      /**
       * One member per subscription kept, by `<mod>/<name>`; null once
       * unsubscribed.
       */
      subscriptions: StateFamily<NowcastSubscription | null>
      /**
       * The members of `subscriptions` kept: this mod's bookkeeping, to find
       * them again when it reloads.
       */
      subscribed: string[]
      /** One member per flow the session's stream delivered, by flow id. */
      flows: StateFamily<NowcastFlow>
      stream: NowcastStream
      /**
       * The conversation entered last, written at each entry; absent until
       * the first. A consumer follows it with a `state.set` hook.
       */
      conversation: NowcastConversation
      /** The last compaction of the main conversation; absent until the first. */
      compaction: NowcastCompaction
      /**
       * The worktrees the session worked in, the most recent work first, at
       * most 16 but for those active or written in (see `wrote`), the one
       * holding the session's directory flagged `active`;
       * one whose root is gone leaves at the next work, after a command of
       * the agent that may move a branch, or at the start or the end of a
       * turn of the main loop. Absent until the session works in a worktree
       * or its directory enters one. Kept whether or not the claude-code
       * brick is enabled.
       */
      worktrees: NowcastWorktree[]
    }
  }
}
