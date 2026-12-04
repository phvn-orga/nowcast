// The system interface on Windows: paths with a drive, written with `\` or
// `/`, compared in the form git prints (`C:/Users/u`); everything under
// `%LOCALAPPDATA%`, the XDG variables ignored; no shell assumed, the
// transcripts read through `$.fs`.

import type { EngineInterface } from 'claude-code'
import type { Paths } from '.'

type $ = EngineInterface

/** A path from the root of a drive (`C:\`, `C:/`) or of a network share (`\\host\share`). */
const FULL = /^([A-Za-z]:[\\/]|[\\/]{2})/

export async function defaultSocket($: $): Promise<string | undefined> {
  const local = await $.env.get('LOCALAPPDATA')
  return local !== undefined && FULL.test(local) ? `${trimmed(local)}\\nowcast\\nowcast.sock` : undefined
}

export const NO_SOCKET = 'neither NOWCAST_SOCKET nor an absolute LOCALAPPDATA is set'

export async function onPath($: $, name: string): Promise<boolean> {
  const dirs = ((await $.env.get('PATH')) ?? '').split(';').filter(dir => FULL.test(dir))
  for (const dir of dirs) {
    if (await $.fs.exists(`${trimmed(dir)}\\${name}.exe`).catch(() => false)) return true
  }
  return false
}

export const paths: Paths = {
  // A path from the root of the current drive (`/x`) is absolute as well:
  // Windows, and the engine, take it on that drive.
  isAbsolute: path => /^[A-Za-z]:\//.test(path) || path.startsWith('/'),
  normalize: path => path.replaceAll('\\', '/').replace(/^[a-z]:/, drive => drive.toUpperCase()),
  parent: path => {
    const dir = path.slice(0, path.lastIndexOf('/'))
    // The root of a drive keeps its separator: `C:` alone is the drive's current directory.
    return dir === '' || /^[A-Za-z]:$/.test(dir) ? `${dir}/` : dir
  },
}

/** Git for Windows, and Git Bash, take `HOME` when set, else the user's profile. */
export async function home($: $): Promise<string | undefined> {
  const [home, profile] = await Promise.all([
    $.env.get('HOME').catch(() => undefined),
    $.env.get('USERPROFILE').catch(() => undefined),
  ])
  const found = home !== undefined && home !== '' ? home : profile
  return found === undefined || found === '' ? undefined : paths.normalize(found)
}

/**
 * The system file lies in Git's installation, wherever it is: git names it
 * itself (`--show-origin`) when it exists.
 */
export async function gitConfigFiles($: $, home: string | undefined): Promise<string[]> {
  const xdg = await $.env.get('XDG_CONFIG_HOME').catch(() => undefined)
  const files: string[] = []
  if (home !== undefined) files.push(`${home}/.gitconfig`)
  // Git takes an empty `XDG_CONFIG_HOME` as unset.
  const config =
    xdg !== undefined && xdg !== '' ? paths.normalize(xdg) : home === undefined ? undefined : `${home}/.config`
  if (config !== undefined) files.push(`${config}/git/config`)
  return files
}

/** Claude Code's home on Windows is the user's profile. */
export async function transcriptsDir($: $): Promise<string | undefined> {
  const config = await $.env.get('CLAUDE_CONFIG_DIR')
  if (config !== undefined && FULL.test(config)) return `${trimmed(config)}\\projects`
  const profile = await $.env.get('USERPROFILE')
  return profile !== undefined && FULL.test(profile) ? `${trimmed(profile)}\\.claude\\projects` : undefined
}

export async function transcripts($: $, dir: string, id: string, separator: string): Promise<string> {
  const projects = await projectDirs($, dir)
  const main = await readAll($, projects.map(project => `${project}\\${id}.jsonl`))
  const subagents: string[] = []
  for (const project of projects) {
    const under = `${project}\\${id}\\subagents`
    const entries = await $.fs.list(under).catch(() => [])
    const names = entries.filter(entry => entry.name.endsWith('.jsonl')).map(entry => entry.name)
    subagents.push(await readAll($, names.sort().map(name => `${under}\\${name}`)))
  }
  return `${main}\n${separator}\n${subagents.join('')}`
}

/** Characters rather than bytes: the first line cut is left out all the same. */
export async function tail($: $, dir: string, id: string, bytes: number): Promise<string> {
  const projects = await projectDirs($, dir)
  const text = await readAll($, projects.map(project => `${project}\\${id}.jsonl`))
  return text.slice(-bytes)
}

/** A directory without the separators that end it. */
function trimmed(dir: string): string {
  return dir.replace(/[\\/]+$/, '')
}

/** The projects' directories under `dir`, in the order a shell's `*` lists them. */
async function projectDirs($: $, dir: string): Promise<string[]> {
  const entries = await $.fs.list(dir)
  return entries
    .filter(entry => entry.kind === 'dir' || entry.isLink)
    .map(entry => entry.name)
    .sort()
    .map(name => `${dir}\\${name}`)
}

/**
 * The files' texts, one after the other. `$.fs.read` takes no file over
 * 4 MiB and no shell is assumed to read it in pieces: such a transcript, like
 * a missing one, is left out.
 */
async function readAll($: $, files: string[]): Promise<string> {
  const texts = await Promise.all(files.map(file => $.fs.read(file).catch(() => '')))
  return texts.join('')
}
