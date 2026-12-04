// Fetches the plugin API's types: Claude Code lays them beside a mod it loads,
// and with no input it loads both mods and exits. A script rather than a
// shell line, so that `nr types` runs the same under sh and under cmd.exe.

import { spawnSync } from 'node:child_process'

const { status, error } = spawnSync(
  'claude -p --input-format stream-json --output-format stream-json --verbose --plugin-dir nowcast --plugin-dir nowcast/example',
  {
    // The shell finds `claude` in `node_modules/.bin` as npm sets it up,
    // `claude.cmd` included on Windows.
    shell: true,
    stdio: ['ignore', 'ignore', 'inherit'],
    env: { ...process.env, CLAUDE_CODE_PLUGIN_DIR_WATCH: '1' },
  },
)
if (error) throw error
process.exit(status ?? 1)
