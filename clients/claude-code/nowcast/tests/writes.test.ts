// Where a shell command line writes (`writes.ts`), read from its text alone.

import { expect, test } from 'claude-code/testing'
import { commandWrites } from '../hooks/writes'

const CWD = '/lab/repo/main'
const HOME = '/home/me'

/** The paths `command` writes from `CWD`, `elsewhere` apart. */
const writes = (command: string) => commandWrites(command, CWD, HOME)
const paths = (command: string) => {
  const { paths, elsewhere } = writes(command)
  expect(elsewhere).toBe(false)
  return paths
}

test('a program that only reads writes nothing; its redirections still write', () => {
  expect(paths('git status && git log --oneline -3 | head')).toEqual([])
  expect(paths('grep -rn foo src | sort | uniq -c; wc -l a b; jq .x f.json')).toEqual([])
  expect(paths('ls 2>/dev/null >&2; cat a 2>&1')).toEqual([])
  expect(paths('cat a > out.txt; echo x >> ../feature/log')).toEqual([`${CWD}/out.txt`, '/lab/repo/feature/log'])
  expect(paths('make --help; cargo --version')).toEqual([])
})

test('a program that writes its arguments writes those paths, resolved from where it runs', () => {
  expect(paths('touch a && mkdir -p b/c')).toEqual([`${CWD}/a`, `${CWD}/b/c`])
  expect(paths('cd ../feature && sed -i s/a/b/ x.ts')).toEqual(['/lab/repo/feature/x.ts'])
  // `mv` writes both ends: the source leaves.
  expect(paths('cp ~/notes.md docs/ && mv old new')).toEqual([`${CWD}/docs`, `${CWD}/new`, `${CWD}/old`])
  expect(paths('tee -a /tmp/t.log < in')).toEqual(['/tmp/t.log'])
  expect(paths('curl -s https://x.test/a -o /tmp/a.html; curl -s https://x.test/b | grep y')).toEqual(['/tmp/a.html'])
})

test('git writes where it runs unless its subcommand only reads', () => {
  expect(paths('git diff --stat && git show HEAD:a')).toEqual([])
  expect(paths('git add -A && git commit -m x')).toEqual([CWD])
  expect(paths(`git -C /lab/repo/feature switch other`)).toEqual(['/lab/repo/feature'])
})

test('a known variable, a subshell and a nested shell are followed', () => {
  expect(paths('D=/lab/repo/feature; cd $D && touch a')).toEqual(['/lab/repo/feature/a'])
  expect(paths('(cd /tmp && touch x) && touch y')).toEqual(['/tmp/x', `${CWD}/y`])
  expect(paths(`bash -c 'cd /tmp && rm -rf out'`)).toEqual(['/tmp/out'])
  expect(paths('touch $HOME/.cache/x')).toEqual([`${HOME}/.cache/x`])
})

test('a program not known writes where it runs', () => {
  expect(paths('./build.sh')).toEqual([CWD])
  expect(paths('cd /lab/repo/feature && nr test')).toEqual(['/lab/repo/feature'])
})

test('a path it cannot tell writes elsewhere', () => {
  expect(writes('cp a "$OUT"').elsewhere).toBe(true)
  expect(writes('cd "$(git rev-parse --show-toplevel)" && make').elsewhere).toBe(true)
  expect(commandWrites('touch a', undefined, HOME).elsewhere).toBe(true)
})

test('a part not known cuts the path before it', () => {
  expect(paths('rm -rf /lab/repo/feature/$X/out')).toEqual(['/lab/repo/feature'])
  expect(paths('rm build/*.o')).toEqual([`${CWD}/build`])
})

test('a loop writes the names it reads where it runs', () => {
  expect(paths('for f in *.md; do sed -i s/a/b/ "$f"; done')).toEqual([CWD])
})

test('a program fed its operands by xargs writes where it runs, unless it only reads', () => {
  expect(paths("find . -name '*.o' | xargs rm -f")).toEqual([CWD])
  expect(paths('git diff --name-only | xargs -n 1 touch')).toEqual([CWD])
  expect(paths('git ls-files | xargs grep -n x')).toEqual([])
})

test('docker run writes the host paths it mounts, but read-only ones and named volumes', () => {
  expect(paths('docker run --rm -v "$PWD":/src img make')).toEqual([CWD])
  expect(paths('docker run --mount type=bind,src=/lab/repo/feature,dst=/src img')).toEqual(['/lab/repo/feature'])
  expect(paths('docker run -v /data:/data:ro -v cache:/cache img')).toEqual([])
})

test('tar extracts wherever its mode letters stand', () => {
  expect(paths('tar -C out -xzf a.tgz')).toEqual([`${CWD}/out`])
  expect(paths('tar xzf a.tgz --directory=/tmp/x')).toEqual(['/tmp/x'])
  expect(paths('tar -tzf a.tgz')).toEqual([])
})

test('a program that writes only with some options is no reader', () => {
  expect(paths(`yq -i '.a = 1' config.yaml`)).toEqual([`${CWD}/config.yaml`])
  expect(paths('yq .a config.yaml')).toEqual([])
  expect(paths('iconv -f latin1 -t utf8 -o out.txt in.txt')).toEqual([`${CWD}/out.txt`])
  expect(paths('source ./env.sh')).toEqual([CWD])
})

test('git -C after an option with a value still names where git writes', () => {
  expect(paths('git -c user.name=x -C /lab/repo/feature commit -m y')).toEqual(['/lab/repo/feature'])
})

test('-h asks for help only alone; --help anywhere', () => {
  expect(paths('chown -h me link')).toEqual([`${CWD}/link`])
  expect(paths('sort -h -o out.txt in')).toEqual([`${CWD}/out.txt`])
  expect(paths('rm --help')).toEqual([])
})

test('command -v after a keyword looks a name up', () => {
  expect(paths('if command -v make >/dev/null; then echo y; fi')).toEqual([])
})

test('the commands of a substitution in an array assignment are read', () => {
  expect(paths('files=($(rm -rf out)); echo')).toEqual([`${CWD}/out`])
})
