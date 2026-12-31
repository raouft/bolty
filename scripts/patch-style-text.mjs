import { readFile, writeFile } from 'node:fs/promises';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { resolve } from 'node:path';

const execFileAsync = promisify(execFile);

const patches = [
  {
    pattern: '@sveltejs/vite-plugin-svelte/src/utils/log.js',
    search: "import { styleText } from 'node:util';",
    replace:
      "import * as nodeUtil from 'node:util';\nconst styleText = nodeUtil.styleText ?? ((_style, text) => String(text));",
  },
  {
    pattern: 'listr2/dist/index.mjs',
    search: 'import { inspect, styleText } from "node:util";',
    replace:
      'import { inspect } from "node:util";\nimport * as nodeUtil from "node:util";\nconst styleText = nodeUtil.styleText ?? ((_style, text) => String(text));',
  },
];

async function findCandidates(pattern) {
  try {
    const { stdout } = await execFileAsync('find', [
      resolve(process.cwd(), 'node_modules'),
      '-path',
      `*${pattern}`,
    ]);
    return stdout
      .split('\n')
      .map((line) => line.trim())
      .filter(Boolean);
  } catch {
    return [];
  }
}

for (const patch of patches) {
  const candidates = await findCandidates(patch.pattern);

  for (const file of candidates) {
    const source = await readFile(file, 'utf8');
    if (!source.includes(patch.search)) {
      continue;
    }

    await writeFile(file, source.replace(patch.search, patch.replace), 'utf8');
  }
}
