// Writes the macOS icon.<name> image sets from packages/ui/src/icons.ts. `--check` fails if they are stale.
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { icons, svgAttributes } from '../packages/ui/src/icons';

const catalog = resolve(import.meta.dir, '../native/apps/macos/Bolty/Resources/Assets.xcassets');
const check = process.argv.includes('--check');

// Xcode's SVG renderer ignores currentColor; template rendering tints the black.
const svg = (name: keyof typeof icons) =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none">${icons[name]
    .map(([tag, attributes]) => {
      const attrs = Object.entries(svgAttributes(attributes))
        .map(([key, value]) => `${key}="${value === 'currentColor' ? '#000' : value}"`)
        .join(' ');
      return `<${tag} ${attrs}/>`;
    })
    .join('')}</svg>\n`;

const contents = (name: string) =>
  `${JSON.stringify(
    {
      images: [{ filename: `${name}.svg`, idiom: 'universal' }],
      info: { author: 'xcode', version: 1 },
      properties: { 'preserves-vector-representation': true, 'template-rendering-intent': 'template' },
    },
    null,
    2,
  )}`;

const expected = new Map<string, string>();
for (const name of Object.keys(icons) as (keyof typeof icons)[]) {
  expected.set(`icon.${name}.imageset/${name}.svg`, svg(name));
  expected.set(`icon.${name}.imageset/Contents.json`, contents(name));
}
const existing = readdirSync(catalog).filter((dir) => dir.startsWith('icon.'));
const stale = existing.filter((dir) => !expected.has(`${dir}/Contents.json`));
const changed = [...expected].filter(([path, body]) => {
  const file = resolve(catalog, path);
  return !existsSync(file) || readFileSync(file, 'utf8') !== body;
});

if (check) {
  if (stale.length || changed.length) {
    console.error('macOS icons are stale; run `bun run icons`.');
    process.exit(1);
  }
} else {
  for (const dir of stale) rmSync(resolve(catalog, dir), { recursive: true });
  for (const dir of existing) {
    for (const file of readdirSync(resolve(catalog, dir))) {
      if (!expected.has(`${dir}/${file}`)) rmSync(resolve(catalog, dir, file));
    }
  }
  for (const [path, body] of changed) {
    mkdirSync(resolve(catalog, path, '..'), { recursive: true });
    writeFileSync(resolve(catalog, path), body);
  }
}
