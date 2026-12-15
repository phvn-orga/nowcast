// The system interface on Linux: Unix paths and the XDG directories.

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
