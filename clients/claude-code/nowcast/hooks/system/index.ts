// What depends on the system the session runs on (`08-windows.md` on the
// design branch, "Organisation du code"): one interface, implemented once per
// system in its own module, `linux` and `windows`, and chosen here, in one
// place. The rest of the mod knows only these functions.
//
// The engine reads which `$` calls a module makes from its source, so `$`
// is passed only to functions called by name: each function below calls one
// module's or the other's.

import type { EngineInterface } from 'claude-code'
import {
  defaultSocket as linuxDefaultSocket,
  NO_SOCKET as LINUX_NO_SOCKET,
  onPath as linuxOnPath,
  paths as linuxPaths,
  home as linuxHome,
  gitConfigFiles as linuxGitConfigFiles,
  transcriptsDir as linuxTranscriptsDir,
  transcripts as linuxTranscripts,
  tail as linuxTail,
} from './linux'
import {
  defaultSocket as windowsDefaultSocket,
  NO_SOCKET as WINDOWS_NO_SOCKET,
  onPath as windowsOnPath,
  paths as windowsPaths,
  home as windowsHome,
  gitConfigFiles as windowsGitConfigFiles,
  transcriptsDir as windowsTranscriptsDir,
  transcripts as windowsTranscripts,
  tail as windowsTail,
} from './windows'

type $ = EngineInterface

/** How the mod reads and compares paths, none of it touching `$`. */
export type Paths = {
  /** Whether a path, as `normalize` gives it, is absolute. */
  isAbsolute: (path: string) => boolean
  /** A path in the form git prints and the mod compares paths in. */
  normalize: (path: string) => string
  /** The directory holding an absolute path, as `normalize` gives it. */
  parent: (path: string) => string
}

/** Whether the session runs on Windows, told by how the engine spells this mod's directory. */
function onWindows($: $): boolean {
  return !$.plugin.root.startsWith('/')
}

/** Where the service listens when `NOWCAST_SOCKET` is unset; undefined when the environment does not tell. */
export function defaultSocket($: $): Promise<string | undefined> {
  return onWindows($) ? windowsDefaultSocket($) : linuxDefaultSocket($)
}

/** Why no socket path is known. */
export function noSocket($: $): string {
  return onWindows($) ? WINDOWS_NO_SOCKET : LINUX_NO_SOCKET
}

/** Whether a file named like the command `name` sits in a directory of `PATH`, relative entries skipped. */
export function onPath($: $, name: string): Promise<boolean> {
  return onWindows($) ? windowsOnPath($, name) : linuxOnPath($, name)
}

export function paths($: $): Paths {
  return onWindows($) ? windowsPaths : linuxPaths
}

/** The home directory git and the shell expand `~` to, as `normalize` gives it. */
export function home($: $): Promise<string | undefined> {
  return onWindows($) ? windowsHome($) : linuxHome($)
}

/** The system and user config files git reads, existing or not, `home` as `home` gives it. */
export function gitConfigFiles($: $, home: string | undefined): Promise<string[]> {
  return onWindows($) ? windowsGitConfigFiles($, home) : linuxGitConfigFiles($, home)
}

/** Where Claude Code keeps the transcripts, one directory per project. */
export function transcriptsDir($: $): Promise<string | undefined> {
  return onWindows($) ? windowsTranscriptsDir($) : linuxTranscriptsDir($)
}

/**
 * The text of the session `id`'s transcripts under `dir`: the main thread's,
 * then the line `separator`, then its subagents'. A file that cannot be read
 * is left out.
 */
export function transcripts($: $, dir: string, id: string, separator: string): Promise<string> {
  return onWindows($) ? windowsTranscripts($, dir, id, separator) : linuxTranscripts($, dir, id, separator)
}

/** The last `bytes` of the main thread's transcript of the session `id` under `dir`. */
export function tail($: $, dir: string, id: string, bytes: number): Promise<string> {
  return onWindows($) ? windowsTail($, dir, id, bytes) : linuxTail($, dir, id, bytes)
}
