// Where a shell command line writes (`05-brique-claude-code.md` on the
// design branch, "Les worktrees de la session"): the classifier that tells,
// for a Bash call Claude Code does not hold read-only, which of the
// directories it runs in it wrote in. A pure function behind one contract,
// `commandWrites`, so that another classifier can take its place.
//
// Read from the command's text alone, never by running anything: a program
// it knows writes the paths its arguments and redirections name, one it
// knows only reads writes nothing, and any other program writes where it
// runs. In doubt, a write.

import { GIT_VALUED, KEYWORDS, argv, basename, gitCommand, resolveDir, simpleCommands } from './actions'

/**
 * What a command line may write: `paths`, files or directories, absolute;
 * `elsewhere` when it may write a place its text does not name (a path built
 * at run time, a program run in a directory not known).
 */
export type Writes = { paths: string[]; elsewhere: boolean }

/** The programs that only read, whatever their arguments; their redirections still write. */
const READERS = new Set([
  '', ':', '[', '[[', '}', 'basename', 'break', 'cat', 'cmp', 'column', 'comm', 'continue', 'cut', 'date', 'df',
  'diff', 'dirname', 'done', 'du', 'echo', 'egrep', 'esac', 'exit', 'export', 'false', 'fgrep', 'fi',
  'file', 'fold', 'for', 'free', 'grep', 'head', 'hexdump', 'id', 'javap', 'jq', 'kill',
  'less', 'local', 'ls', 'lsb_release', 'lsof', 'lspci', 'man', 'md5sum', 'nl', 'nproc', 'od',
  'paste', 'pdfinfo', 'pgrep', 'pkill', 'printenv', 'printf', 'ps', 'pwd', 'read', 'readlink',
  'realpath', 'return', 'rev', 'rg', 'seq', 'set', 'sha256sum', 'shift', 'sleep', 'ss', 'stat',
  'strings', 'tail', 'test', 'tr', 'trap', 'true', 'type', 'uname', 'uniq', 'unset', 'uptime', 'wait',
  'wc', 'which', 'whoami', 'case', 'in', 'then', 'fi', 'shellcheck', 'actionlint', 'ssh',
  'gh', 'brew', 'rustup', 'systemctl', 'journalctl', 'mypy', 'command', 'col', 'tac',
  'base64', 'bc', 'xdg-open', 'sha1sum', 'cksum', 'numfmt', 'expr', 'hostname', 'tty', 'groups', 'locale',
  'depcruise', 'iw', 'ip', 'lscpu', 'lsblk', 'getent', 'dig', 'host', 'ping', 'apt-cache', 'tput', 'stty',
])

/** The git subcommands that change neither the worktree, its index nor its refs. */
const GIT_READS = new Set([
  'blame', 'cat-file', 'check-ignore', 'cherry', 'count-objects', 'describe', 'diff', 'for-each-ref',
  'grep', 'help', 'log', 'ls-files', 'ls-remote', 'ls-tree', 'merge-base', 'merge-tree', 'name-rev',
  'range-diff', 'reflog', 'rev-list', 'rev-parse', 'shortlog', 'show', 'show-ref', 'status', 'var',
  'version', 'whatchanged',
])

/**
 * The paths a shell command line run in `cwd` may write, `home` standing for
 * `~` and `$HOME`. A variable set earlier on the line to a known value is
 * read as that value, a `cd` to it followed.
 */
export function commandWrites(command: string, cwd: string | undefined, home?: string): Writes {
  const paths = new Set<string>()
  let elsewhere = false
  const vars = new Map<string, string>()
  if (home !== undefined) vars.set('HOME', home)
  // Variables a loop or `read` fills: names, most often, of files where the loop runs.
  const loops = new Set<string>()
  // A function's body is read where it is defined; a call writes nothing more.
  const functions = new Set([...command.matchAll(/(?:^|[\s;&|(])(?:function\s+)?([\w.-]+)\s*\(\)\s*\{/g)].map(m => m[1] as string))
  /** A word with its known variables and `~` expanded; a `$` left marks what is not known. */
  const expand = (word: string, dir: string | undefined): string => {
    let out = word.replace(/\$\{(\w+)\}|\$(\w+)/g, (all, braced, plain) => {
      const name = (braced ?? plain) as string
      if (name === 'PWD' && dir !== undefined) return dir
      // A loop's names and a function's arguments: most often relative to where they run.
      if (loops.has(name) || /^[1-9@*#]$/.test(name)) return LOOPED
      return vars.get(name) ?? all
    })
    if (home !== undefined) out = out.replace(/^~(?=\/|$)/, home)
    return out
  }
  /** `path` from `dir`, cut before the first part not known (a variable, a glob); undefined when nothing is left. */
  const place = (dir: string | undefined, path: string): string | undefined => {
    const expanded = expand(path, dir)
    const cut = expanded.search(/[$`*?[]|\(\.\.\.\)/)
    const known = cut < 0 ? expanded : expanded.slice(0, expanded.lastIndexOf('/', cut) + 1)
    if (known === '' && cut === 0) return undefined
    return known.startsWith('~') ? undefined : resolveDir(dir, known === '' ? '.' : known)
  }
  /** Records a write of `path` from `dir`; a path not known writes elsewhere. */
  const write = (dir: string | undefined, path: string) => {
    if (/^\/dev\//.test(path)) return
    const resolved = place(dir, path)
    if (resolved === undefined) elsewhere = true
    else if (!resolved.startsWith('/dev/')) paths.add(resolved)
  }
  // The directory each subshell moved to; a subshell starts in the one around it.
  const dirs = new Map<string, string | undefined>([['', cwd]])
  const dirOf = (group: string): string | undefined =>
    dirs.has(group) ? dirs.get(group) : dirOf(group.slice(0, group.lastIndexOf('/')))
  let mktemp = false
  for (const { words, depth, group, redirects } of simpleCommands(command)) {
    const dir = dirOf(group)
    for (const { op, target } of redirects) {
      // `>&2`, `2>&1`: a descriptor, not a file.
      if (op.includes('>') && !(op.endsWith('&') && /^(\d+|-)$/.test(target))) write(dir, target)
    }
    // `command -v name` looks a name up.
    const first = words.findIndex(word => !KEYWORDS.includes(word) && !/^[A-Za-z_]\w*\+?=/.test(word))
    if (words[first] === 'command' && ['-v', '-V'].includes(words[first + 1] ?? '')) continue
    let args = argv(words)
    // A program held in a variable: `$B daemon`, `ab="agent-browser --session x"; $ab open`.
    const held = /^\$\{?(\w+)\}?$/.exec(args[0] ?? '')
    if (held !== null && vars.has(held[1] as string)) args = [...(vars.get(held[1] as string) as string).split(/\s+/), ...args.slice(1)]
    const program = basename(args[0] ?? '')
    // `NAME=value` alone sets a shell variable; `$(mktemp ...)` makes a temporary path.
    if (args.length === 0 || program === 'export' || program === 'local') {
      for (const word of args.length === 0 ? words : args.slice(1)) {
        const match = /^([A-Za-z_]\w*)\+?=(.*)$/.exec(word)
        if (match === null) continue
        const name = match[1] as string
        const value = match[2] === '$(...)' && mktemp ? '/tmp/mktemp' : expand(match[2] as string, dir)
        loops.delete(name)
        if (value.startsWith(LOOPED)) loops.add(name)
        else if (/[$`]/.test(value)) vars.delete(name)
        else vars.set(name, value)
      }
    }
    mktemp = program === 'mktemp'
    if (program === 'for' || program === 'select') loops.add(args[1] ?? '')
    if (program === 'read') for (const name of args.slice(1).filter(arg => !arg.startsWith('-'))) loops.add(name)
    if (program === 'cd' || program === 'pushd' || program === 'popd') {
      if (depth === 0) dirs.set(group, program === 'popd' ? undefined : args[1] === undefined ? undefined : place(dir, args[1]))
      continue
    }
    if (program === 'mktemp' || functions.has(program) || functions.has(args[0] ?? '')) continue
    // Cargo builds where `CARGO_TARGET_DIR` says.
    const target = words.find(word => word.startsWith('CARGO_TARGET_DIR='))
    if (program === 'cargo' && target !== undefined) write(dir, target.slice('CARGO_TARGET_DIR='.length))
    // `bash -c '...'` runs a command line of its own.
    if (['bash', 'sh', 'zsh'].includes(program) && args.includes('-c')) {
      const inner = args[args.indexOf('-c') + 1]
      if (inner !== undefined) {
        const nested = commandWrites(inner, dir, home)
        for (const path of nested.paths) paths.add(path)
        elsewhere ||= nested.elsewhere
        continue
      }
    }
    for (const target of programWrites(program, args.slice(1))) {
      if (target === RUN_DIR) {
        if (dir === undefined) elsewhere = true
        else paths.add(dir)
      } else if (target === ELSEWHERE) elsewhere = true
      else write(dir, target)
    }
  }
  return { paths: [...paths], elsewhere }
}

/** What a loop's variable stands for: a name not known, relative to where it runs. */
const LOOPED = 'L*'

/** The directory the program runs in. */
const RUN_DIR = Symbol('run dir')
/** A place the text does not name. */
const ELSEWHERE = Symbol('elsewhere')
type Target = string | typeof RUN_DIR | typeof ELSEWHERE

/** What a program writes, given its arguments: paths relative to where it runs, or markers. */
function programWrites(program: string, args: string[]): Target[] {
  const operands = args.filter(arg => !arg.startsWith('-'))
  const has = (...options: string[]) => args.some(arg => options.includes(arg) || options.some(o => o.startsWith('--') && arg.startsWith(`${o}=`)))
  const valueOf = (...options: string[]): string | undefined => {
    for (let i = 0; i < args.length; i++) {
      const arg = args[i] as string
      if (options.includes(arg)) return args[i + 1]
      const long = options.find(o => o.startsWith('--') && arg.startsWith(`${o}=`))
      if (long !== undefined) return arg.slice(long.length + 1)
    }
    return undefined
  }
  if (READERS.has(program)) return program === 'gh' ? ghWrites(args) : []
  // Asking a program how to call it, or what it is, writes nothing.
  const own = args.includes('--') ? args.slice(0, args.indexOf('--')) : args
  // A lone `-h`: elsewhere it often means something else (`chown -h`, `sort -h`).
  if (own.includes('--help') || (args.length === 1 && args[0] === '-h') || (args.length > 0 && args.every(arg => ['--version', '-V', '-version', 'version', 'help'].includes(arg)))) return []
  switch (program) {
    case 'sed':
      return has('-i', '--in-place') || args.some(arg => /^-[a-zA-Z]*i/.test(arg)) ? sedFiles(args) : []
    case 'perl':
      return args.some(arg => /^-[a-zA-Z]*i/.test(arg)) ? sedFiles(args) : [RUN_DIR]
    case 'awk':
    case 'gawk':
      return has('-i') ? [RUN_DIR] : []
    case 'sort':
      return valueOf('-o', '--output') === undefined ? [] : [valueOf('-o', '--output') as string]
    case 'tee':
    case 'touch':
    case 'mkdir':
    case 'rmdir':
    case 'rm':
    case 'chmod':
    case 'chown':
    case 'truncate':
    case 'unlink':
    case 'shred':
      return operands.length > 0 ? operands.slice(program === 'chmod' || program === 'chown' ? 1 : 0) : []
    case 'cp':
    case 'install':
    case 'rsync':
    case 'scp':
      return destination(args)
    case 'mv':
      return [...destination(args), ...operands.slice(0, -1)]
    case 'ln':
      return operands.length > 1 ? [operands.at(-1) as string] : operands.length === 1 ? [RUN_DIR] : []
    case 'find':
      return has('-delete', '-exec', '-execdir', '-ok', '-fprint', '-fprintf', '-fls') ? findRoots(args) : []
    case 'tar':
      return tarWrites(args)
    case 'unzip':
      return has('-l', '-t', '-p', '-Z', '-v') ? [] : [valueOf('-d') ?? RUN_DIR]
    case 'curl':
      return curlWrites(args)
    case 'wget':
      return valueOf('-O', '--output-document') === '-' ? [] : [valueOf('-O', '--output-document') ?? valueOf('-P') ?? RUN_DIR]
    case 'dpkg':
      return has('-s', '--status', '-l', '--list', '-L', '--listfiles', '-S', '--search', '-p', '--print-avail') ? [] : [RUN_DIR]
    case 'strip':
      return valueOf('-o') === undefined ? operands : [valueOf('-o') as string]
    case 'nowcast': {
      // The service keeps its state under the XDG directories, never where the command runs.
      const sub = args.filter((arg, i) => !arg.startsWith('-') && !['--socket', '--session'].includes(args[i - 1] ?? ''))[0]
      return ['get', 'status', 'watch', 'subscribe', 'unsubscribe', 'refresh', 'bricks', 'setup', 'reload', 'daemon', 'help', undefined].includes(sub)
        ? []
        : [RUN_DIR]
    }
    case 'yq':
      return has('-i', '--inplace') ? sedFiles(args) : []
    case 'iconv':
      return valueOf('-o', '--output') === undefined ? [] : [valueOf('-o', '--output') as string]
    case 'xxd':
      return has('-r') && operands.length > 1 ? [operands.at(-1) as string] : []
    case 'dpkg-deb':
      if (has('-x', '--extract', '-X', '--vextract', '-R', '--raw-extract')) return [operands.at(-1) ?? RUN_DIR]
      return has('-b', '--build') ? [RUN_DIR] : []
    case 'pdftotext':
      return operands.length > 1 && operands[1] !== '-' ? [operands[1] as string] : []
    case 'convert':
    case 'magick':
      return operands.length > 1 ? [operands.at(-1) as string] : []
    case 'git':
      return gitWrites(args)
    case 'cargo':
      return cargoWrites(args)
    case 'docker':
      return dockerWrites(args)
    case 'agent-browser':
      return operands.includes('screenshot') && /\.(png|jpe?g|webp)$/.test(operands.at(-1) ?? '') ? [operands.at(-1) as string] : []
    case 'biome':
      return has('--write', '--fix', '--apply', '--apply-unsafe') ? [RUN_DIR] : []
    case 'prettier':
      return has('--write', '-w') ? [RUN_DIR] : []
    case 'eslint':
      return has('--fix') ? [RUN_DIR] : []
    case 'ruff':
      return (operands[0] === 'format' && !has('--check', '--diff')) || has('--fix') ? [RUN_DIR] : []
    case 'tsc':
      return has('--noEmit', '-v', '--version', '--listFilesOnly', '--showConfig') ? [] : [RUN_DIR]
    case 'wt':
      return wtWrites(args)
    case 'chezmoi':
      return args.some(arg => ['execute-template', 'status', 'diff', 'data', 'source-path', 'cat', 'managed'].includes(arg)) ? [] : [RUN_DIR]
    case 'vite':
      return operands[0] === 'build' ? [valueOf('--outDir') ?? RUN_DIR] : [RUN_DIR]
    case 'unshare':
    case 'flock':
      return runWrites(args)
    case 'claude': {
      const said = operands.join(' ')
      return /\b(plugin validate|mcp list|auth status)\b/.test(said) ? [] : [RUN_DIR]
    }
    case 'npm':
    case 'pnpm':
    case 'yarn':
    case 'bun':
      return packageWrites(args)
    case 'npx':
    case 'nlx':
    case 'bunx':
    case 'uvx':
      return runWrites(args)
    case 'uv':
      return operands[0] === 'run' ? runWrites(args.slice(args.indexOf('run') + 1)) : [RUN_DIR]
    case 'xargs': {
      // The program's operands come from its input: one that is not a reader writes where it runs.
      const at = xargsProgram(args)
      if (at < 0 || READERS.has(basename(args[at] as string))) return []
      return [...runWrites(args.slice(at)), RUN_DIR]
    }
    case 'bash':
    case 'sh':
    case 'zsh':
      return [RUN_DIR]
    default:
      return [RUN_DIR]
  }
}

/** The files of `sed -i` or `perl -pi`: its operands but the script, unless `-e` or `-f` gives it. */
function sedFiles(args: string[]): Target[] {
  const operands: string[] = []
  let script = !args.some(arg => arg === '-e' || arg === '-f' || arg === '--expression')
  for (let i = 0; i < args.length; i++) {
    const arg = args[i] as string
    if (arg === '-e' || arg === '-f' || arg === '--expression') i++
    else if (!arg.startsWith('-')) {
      if (script) script = false
      else operands.push(arg)
    }
  }
  return operands.length > 0 ? operands : [RUN_DIR]
}

/** Where `cp`, `mv` or `rsync` copies to: `-t`'s directory, else the last operand. */
function destination(args: string[]): Target[] {
  const t = args.findIndex(arg => arg === '-t' || arg === '--target-directory')
  if (t >= 0 && args[t + 1] !== undefined) return [args[t + 1] as string]
  const long = args.find(arg => arg.startsWith('--target-directory='))
  if (long !== undefined) return [long.slice('--target-directory='.length)]
  const operands = args.filter(arg => !arg.startsWith('-'))
  // `rsync` and `scp` name a remote as `host:path`.
  const last = operands.at(-1)
  if (last === undefined) return []
  return /^[\w.@-]+:/.test(last) ? [] : [last]
}

/** The roots `find` searches, which `-delete` or `-exec` may write in. */
function findRoots(args: string[]): Target[] {
  const roots: string[] = []
  for (const arg of args) {
    if (arg.startsWith('-') || arg === '(' || arg === '!') break
    roots.push(arg)
  }
  return roots.length > 0 ? roots : [RUN_DIR]
}

function tarWrites(args: string[]): Target[] {
  // Short options come grouped anywhere (`-C out -xzf a.tgz`), or as a first word without a dash (`xzf`).
  const groups = args.filter((arg, i) => /^-[a-zA-Z]+$/.test(arg) || (i === 0 && /^[a-zA-Z]+$/.test(arg)))
  const option = (short: string, long: string) => args.includes(`--${long}`) || groups.some(group => group.includes(short))
  const file = (() => {
    for (let i = 0; i < args.length; i++) {
      const arg = args[i] as string
      if (arg === '-f' || arg === '--file') return args[i + 1]
      if (arg.startsWith('--file=')) return arg.slice(7)
      if (/^-?[a-zA-Z]*f$/.test(arg) && !arg.startsWith('--')) return args[i + 1]
    }
    return undefined
  })()
  if (option('x', 'extract') || option('x', 'get')) {
    const c = args.findIndex(arg => arg === '-C' || arg === '--directory')
    const long = args.find(arg => arg.startsWith('--directory='))
    if (long !== undefined) return [long.slice('--directory='.length)]
    return [c >= 0 && args[c + 1] !== undefined ? (args[c + 1] as string) : RUN_DIR]
  }
  if (option('c', 'create') || option('r', 'append') || option('u', 'update')) return file === undefined || file === '-' ? [] : [file]
  return []
}

function curlWrites(args: string[]): Target[] {
  const out: Target[] = []
  for (let i = 0; i < args.length; i++) {
    const arg = args[i] as string
    const value = args[i + 1]
    if (['-o', '--output', '-D', '--dump-header', '-c', '--cookie-jar', '--trace', '--trace-ascii'].includes(arg)) {
      if (value !== undefined && value !== '-') out.push(value)
      i++
    } else if (['-O', '--remote-name', '-J', '--remote-name-all'].includes(arg)) out.push(RUN_DIR)
    else if (arg === '--output-dir' && value !== undefined) {
      out.push(value)
      i++
    } else if (/^-[a-zA-Z]+$/.test(arg) && !arg.startsWith('--')) {
      // Short options grouped: `-sLo file`, `-sO`.
      if (arg.endsWith('o') || arg.endsWith('D') || arg.endsWith('c')) {
        if (value !== undefined && value !== '-') out.push(value)
        i++
      } else if (arg.includes('O')) out.push(RUN_DIR)
    }
  }
  return out
}

/** `gh` writes on the disk only to check a branch out, clone or download. */
function ghWrites(args: string[]): Target[] {
  const words: string[] = []
  for (let i = 0; i < args.length; i++) {
    const arg = args[i] as string
    if (arg === '-R' || arg === '--repo') i++
    else if (!arg.startsWith('-')) words.push(arg)
  }
  const [noun, verb] = words
  if (noun === 'pr' && verb === 'checkout') return [RUN_DIR]
  if ((noun === 'repo' || noun === 'gist') && verb === 'clone') return [words[3] ?? RUN_DIR]
  if ((noun === 'run' || noun === 'release') && verb === 'download') {
    const d = args.findIndex(arg => arg === '-D' || arg === '--dir')
    return [d >= 0 && args[d + 1] !== undefined ? (args[d + 1] as string) : RUN_DIR]
  }
  return []
}

/** What a git command writes: the worktree it acts on (`-C` included), unless its subcommand only reads. */
function gitWrites(args: string[]): Target[] {
  const { sub, rest } = gitCommand(args, undefined)
  // `-C a -C b` runs in `a/b`; left to resolve from where git runs.
  let where: Target = RUN_DIR
  for (let i = 0; i < args.length && (args[i] as string).startsWith('-'); i += GIT_VALUED.includes(args[i] as string) ? 2 : 1) {
    if (args[i] !== '-C' || args[i + 1] === undefined) continue
    const next = args[i + 1] as string
    where = where === RUN_DIR || next.startsWith('/') || next.startsWith('~') ? next : `${where as string}/${next}`
  }
  if (sub === undefined || args.includes('--version') || args.includes('--help')) return []
  if (sub === 'clone') {
    const operands: string[] = []
    for (let i = 0; i < rest.length; i++) {
      const arg = rest[i] as string
      if (['-b', '--branch', '--depth', '-o', '--origin', '-c', '--config', '--reference', '-u', '--template', '-j', '--jobs', '--separate-git-dir'].includes(arg)) i++
      else if (!arg.startsWith('-')) operands.push(arg)
    }
    return [operands[1] ?? RUN_DIR]
  }
  if (sub === 'init') return [rest.find(arg => !arg.startsWith('-')) ?? where]
  if (GIT_READS.has(sub)) return sub === 'diff' && rest.some(arg => arg.startsWith('--output')) ? [where] : []
  const operands = rest.filter(arg => !arg.startsWith('-'))
  const listing = (flags: string[]) => rest.length === 0 || rest.every(arg => flags.includes(arg) || arg.startsWith('--format') || arg.startsWith('--sort') || arg.startsWith('--points-at') || arg.startsWith('--contains'))
  switch (sub) {
    case 'branch':
      return listing(['-a', '-r', '-v', '-vv', '--all', '--remotes']) || rest.some(arg => ['--show-current', '--list', '-l'].includes(arg)) ? [] : [where]
    case 'tag':
      return listing(['-l', '--list', '-n']) ? [] : [where]
    case 'remote':
      return listing(['-v', '--verbose']) || operands[0] === 'get-url' || operands[0] === 'show' ? [] : [where]
    case 'config':
      return rest.some(arg => ['--get', '--get-all', '--get-regexp', '--list', '-l', '--show-origin', '--show-scope'].includes(arg)) || operands.length === 1 ? [] : [where]
    case 'stash':
      return ['list', 'show'].includes(operands[0] ?? '') ? [] : [where]
    case 'worktree':
      if (operands[0] === 'list') return []
      if (operands[0] === 'add') return [operands[1] ?? ELSEWHERE]
      return operands[0] === 'remove' ? [operands[1] ?? ELSEWHERE] : [where]
    case 'symbolic-ref':
      return operands.length <= 1 ? [] : [where]
    case 'archive':
      return rest.some(arg => arg === '-o' || arg.startsWith('--output')) ? [where] : []
    case 'apply':
      return rest.includes('--check') ? [] : [where]
    case 'sparse-checkout':
      return operands[0] === 'list' ? [] : [where]
    default:
      return [where]
  }
}

function cargoWrites(args: string[]): Target[] {
  const sub = args.find(arg => !arg.startsWith('-'))
  if (sub === undefined || args.includes('--version') || args.includes('-V')) return []
  if (['search', 'info', 'metadata', 'tree', 'help', 'locate-project', 'pkgid', 'verify-project', 'fetch'].includes(sub)) return []
  if (sub === 'fmt' && args.includes('--check')) return []
  const manifest = args.findIndex(arg => arg === '--manifest-path')
  return [manifest >= 0 && args[manifest + 1] !== undefined ? (args[manifest + 1] as string) : RUN_DIR]
}

function dockerWrites(args: string[]): Target[] {
  const sub = args.find(arg => !arg.startsWith('-'))
  if (sub === 'build' || sub === 'buildx') {
    const out = args.findIndex(arg => arg === '-o' || arg === '--output')
    if (out >= 0 && args[out + 1] !== undefined) return [(args[out + 1] as string).replace(/^type=local,dest=/, '')]
    const long = args.find(arg => arg.startsWith('--output='))
    return long === undefined ? [] : [long.slice('--output='.length)]
  }
  if (sub === 'run') {
    // A mounted host path may be written; a named volume is not one.
    const mounts: Target[] = []
    for (let i = 0; i < args.length; i++) {
      const arg = args[i] as string
      const volume = arg === '-v' || arg === '--volume' ? args[++i] : arg.startsWith('--volume=') ? arg.slice(9) : undefined
      const mount = arg === '--mount' ? args[++i] : arg.startsWith('--mount=') ? arg.slice(8) : undefined
      if (volume !== undefined) {
        const [host = '', , options = ''] = volume.split(':')
        if (/^[/.~$]/.test(host) && !options.split(',').includes('ro')) mounts.push(host)
      } else if (mount !== undefined) {
        const fields = Object.fromEntries(mount.split(',').map(field => [field.split('=')[0], field.split('=')[1] ?? '']))
        const host = fields.src ?? fields.source
        if (fields.type === 'bind' && host !== undefined && !('readonly' in fields) && !('ro' in fields)) mounts.push(host)
      }
    }
    return mounts
  }
  return []
}

/** `wt switch`, `wt list` and `wt config` leave the worktrees as they are. */
function wtWrites(args: string[]): Target[] {
  const operands: string[] = []
  for (let i = 0; i < args.length; i++) {
    const arg = args[i] as string
    if (arg === '-C' || arg === '-b' || arg === '--base') i++
    else if (!arg.startsWith('-')) operands.push(arg)
  }
  const sub = operands[0]
  if (sub === 'list' || sub === 'config' || sub === undefined) return []
  // A worktree created or removed is named by its branch, not its path: it
  // is not one the command runs in, whose writes are all that is asked.
  if (sub === 'switch' || sub === 'remove') return []
  return [RUN_DIR]
}

/** `npm`, `pnpm`, `yarn`: reading a registry writes nothing; `exec` runs another program. */
function packageWrites(args: string[]): Target[] {
  const operands: string[] = []
  for (let i = 0; i < args.length; i++) {
    const arg = args[i] as string
    if (['--filter', '-F', '-C', '--dir', '--prefix', '-w', '--workspace'].includes(arg)) i++
    else if (!arg.startsWith('-')) operands.push(arg)
  }
  const sub = operands[0]
  if (sub === undefined || args.includes('--version') || args.includes('-v')) return []
  if (['view', 'info', 'show', 'search', 'outdated', 'ls', 'list', 'why', 'root', 'bin', 'help', 'config'].includes(sub)) return []
  if (sub === 'exec' || sub === 'dlx' || sub === 'x') return runWrites(args.slice(args.indexOf(sub) + 1))
  if (sub === 'deploy' || sub === 'pack') return [operands[1] ?? RUN_DIR]
  return [RUN_DIR]
}

/** Where the program `xargs` runs starts in its arguments, -1 without one. */
function xargsProgram(args: string[]): number {
  for (let i = 0; i < args.length; i++) {
    const arg = args[i] as string
    if (['-I', '-n', '-P', '-L', '-d', '-s', '-a', '-E', '--max-args', '--max-procs', '--delimiter', '--arg-file'].includes(arg)) i++
    else if (!arg.startsWith('-')) return i
  }
  return -1
}

/** A program that runs the program its operands name (`npx biome check`, `uv run pytest`). */
function runWrites(args: string[]): Target[] {
  const at = args.findIndex(arg => !arg.startsWith('-'))
  if (at < 0) return []
  const program = basename(argv(args.slice(at))[0] ?? '')
  return programWrites(program, args.slice(at + 1))
}
