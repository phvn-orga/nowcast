// What depends on the system, module by module: what each reads from the
// environment, and how each spells and compares paths. Plain functions, so
// both run on either system.

import type { EngineInterface } from 'claude-code'
import { expect, test } from 'claude-code/testing'
import * as linux from '../hooks/system/linux'
import * as windows from '../hooks/system/windows'

/** A `$` holding only an environment, and the files `$.fs.exists` finds. */
function fake(env: Record<string, string>, files: string[] = []): EngineInterface {
  return {
    env: { get: async (name: string) => env[name] },
    fs: { exists: async (path: string) => files.includes(path) },
  } as never
}

test('on Linux, the socket is under XDG_RUNTIME_DIR, LOCALAPPDATA ignored', async () => {
  expect(await linux.defaultSocket(fake({ XDG_RUNTIME_DIR: '/run/user/1000' }))).toBe('/run/user/1000/nowcast/nowcast.sock')
  expect(await linux.defaultSocket(fake({ LOCALAPPDATA: 'C:\\Users\\u\\AppData\\Local' }))).toBeUndefined()
  expect(await linux.defaultSocket(fake({ XDG_RUNTIME_DIR: 'relative' }))).toBeUndefined()
})

test('on Windows, the socket is under LOCALAPPDATA, XDG_RUNTIME_DIR ignored', async () => {
  const local = 'C:\\Users\\u\\AppData\\Local'
  expect(await windows.defaultSocket(fake({ LOCALAPPDATA: local }))).toBe(`${local}\\nowcast\\nowcast.sock`)
  expect(await windows.defaultSocket(fake({ LOCALAPPDATA: `${local}\\` }))).toBe(`${local}\\nowcast\\nowcast.sock`)
  expect(await windows.defaultSocket(fake({ LOCALAPPDATA: 'C:/Users/u/AppData/Local' }))).toBe(
    'C:/Users/u/AppData/Local\\nowcast\\nowcast.sock',
  )
  expect(await windows.defaultSocket(fake({ XDG_RUNTIME_DIR: '/run/user/1000' }))).toBeUndefined()
  expect(await windows.defaultSocket(fake({ LOCALAPPDATA: 'relative' }))).toBeUndefined()
})

test('on Windows, PATH splits on semicolons and the command is an .exe', async () => {
  const PATH = 'C:\\Windows;relative;C:\\Users\\u\\bin\\'
  expect(await windows.onPath(fake({ PATH }, ['C:\\Users\\u\\bin\\nowcast.exe']), 'nowcast')).toBe(true)
  expect(await windows.onPath(fake({ PATH }, ['C:\\Users\\u\\bin\\nowcast']), 'nowcast')).toBe(false)
  expect(await windows.onPath(fake({ PATH: 'relative' }, ['relative\\nowcast.exe']), 'nowcast')).toBe(false)
  expect(await linux.onPath(fake({ PATH: '/usr/bin:/home/u/bin/' }, ['/home/u/bin/nowcast']), 'nowcast')).toBe(true)
})

test('on Windows, a path takes the form git prints, its drive absolute', () => {
  expect(windows.paths.normalize('c:\\Users\\u\\a.ts')).toBe('C:/Users/u/a.ts')
  expect(windows.paths.normalize('C:/Users/u')).toBe('C:/Users/u')
  expect(windows.paths.isAbsolute('C:/Users/u')).toBe(true)
  expect(windows.paths.isAbsolute('/lab/x')).toBe(true)
  expect(windows.paths.isAbsolute('C:x')).toBe(false)
  expect(windows.paths.isAbsolute('src/a.ts')).toBe(false)
  expect(windows.paths.parent('C:/Users/u/a.ts')).toBe('C:/Users/u')
  expect(windows.paths.parent('C:/a.ts')).toBe('C:/')
  expect(windows.paths.parent('/a.ts')).toBe('/')
  expect(linux.paths.normalize('/a\\b')).toBe('/a\\b')
  expect(linux.paths.parent('/a.ts')).toBe('/')
})

test("on Windows, git's home is HOME, else the user's profile; no system file is guessed", async () => {
  expect(await windows.home(fake({ USERPROFILE: 'C:\\Users\\u' }))).toBe('C:/Users/u')
  expect(await windows.home(fake({ HOME: 'D:\\home', USERPROFILE: 'C:\\Users\\u' }))).toBe('D:/home')
  expect(await windows.gitConfigFiles(fake({}), 'C:/Users/u')).toEqual(['C:/Users/u/.gitconfig', 'C:/Users/u/.config/git/config'])
  expect(await windows.gitConfigFiles(fake({ XDG_CONFIG_HOME: 'D:\\config' }), 'C:/Users/u')).toEqual([
    'C:/Users/u/.gitconfig',
    'D:/config/git/config',
  ])
  expect(await linux.gitConfigFiles(fake({}), '/home/u')).toEqual(['/etc/gitconfig', '/home/u/.gitconfig', '/home/u/.config/git/config'])
})

test("on Windows, the transcripts are under CLAUDE_CONFIG_DIR, else the user's profile", async () => {
  expect(await windows.transcriptsDir(fake({ USERPROFILE: 'C:\\Users\\u' }))).toBe('C:\\Users\\u\\.claude\\projects')
  expect(await windows.transcriptsDir(fake({ CLAUDE_CONFIG_DIR: 'D:\\claude\\', USERPROFILE: 'C:\\Users\\u' }))).toBe(
    'D:\\claude\\projects',
  )
  expect(await windows.transcriptsDir(fake({ HOME: '/home/u' }))).toBeUndefined()
})
