// The system interface on Windows: paths with a drive, written with `\` or
// `/`, compared in the form git prints (`C:/Users/u`); everything under
// `%LOCALAPPDATA%`, the XDG variables ignored; no shell assumed.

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

/** A directory without the separators that end it. */
function trimmed(dir: string): string {
  return dir.replace(/[\\/]+$/, '')
}
