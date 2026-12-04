// The system interface on Linux: Unix paths, the XDG directories, and `sh`
// to read the transcripts, which may be larger than `$.fs.read` takes.

import type { EngineInterface } from 'claude-code'
import type { Paths } from '.'

type $ = EngineInterface

export async function defaultSocket($: $): Promise<string | undefined> {
  const runtime = await $.env.get('XDG_RUNTIME_DIR')
  return runtime?.startsWith('/') ? `${runtime}/nowcast/nowcast.sock` : undefined
}

export const NO_SOCKET = 'neither NOWCAST_SOCKET nor an absolute XDG_RUNTIME_DIR is set'

export async function onPath($: $, name: string): Promise<boolean> {
  const dirs = ((await $.env.get('PATH')) ?? '').split(':').filter(dir => dir.startsWith('/'))
  for (const dir of dirs) {
    if (await $.fs.exists(`${dir.replace(/\/+$/, '')}/${name}`).catch(() => false)) return true
  }
  return false
}

export const paths: Paths = {
  isAbsolute: path => path.startsWith('/'),
  normalize: path => path,
  parent: path => path.slice(0, path.lastIndexOf('/')) || '/',
}

export function home($: $): Promise<string | undefined> {
  return $.env.get('HOME').catch(() => undefined)
}

export async function gitConfigFiles($: $, home: string | undefined): Promise<string[]> {
  const xdg = await $.env.get('XDG_CONFIG_HOME').catch(() => undefined)
  const files = ['/etc/gitconfig']
  if (home !== undefined) files.push(`${home}/.gitconfig`)
  // Git takes an empty `XDG_CONFIG_HOME` as unset.
  const config = xdg !== undefined && xdg !== '' ? xdg : home === undefined ? undefined : `${home}/.config`
  if (config !== undefined) files.push(`${config}/git/config`)
  return files
}

export async function transcriptsDir($: $): Promise<string | undefined> {
  const config = await $.env.get('CLAUDE_CONFIG_DIR')
  if (config?.startsWith('/')) return `${config}/projects`
  const home = await $.env.get('HOME')
  return home?.startsWith('/') ? `${home}/.claude/projects` : undefined
}

export function transcripts($: $, dir: string, id: string, separator: string): Promise<string> {
  const script = 'cat "$1"/*/"$2".jsonl 2>/dev/null; printf \'\\n%s\\n\' "$3"; cat "$1"/*/"$2"/subagents/*.jsonl 2>/dev/null'
  return shell($, script, [dir, id, separator])
}

export function tail($: $, dir: string, id: string, bytes: number): Promise<string> {
  return shell($, 'tail -c "$3" "$1"/*/"$2".jsonl 2>/dev/null', [dir, id, String(bytes)])
}

/** Runs `sh -c script` with arguments, and returns its standard output. */
async function shell($: $, script: string, args: string[]): Promise<string> {
  let out = ''
  const child = $.process.spawn({ argv: ['sh', '-c', script, 'sh', ...args] })
  for await (const { stream, text } of child) {
    if (stream === 'stdout') out += text
  }
  return out
}
