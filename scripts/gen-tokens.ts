// Generates the CSS and Swift palettes from design/tokens.json. `--check` fails if either is stale.
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { formatHex, parse } from 'culori';

type Theme = Record<string, string>;
const root = resolve(import.meta.dir, '..');
const tokens = JSON.parse(readFileSync(resolve(root, 'design/tokens.json'), 'utf8')) as {
  light: Theme;
  dark: Theme;
  shadow: string;
  labels: string[];
};
const HEADER = 'Generated from design/tokens.json by `bun run tokens`. Do not edit.';
// Text inside an email rendered on a light canvas keeps light-theme surfaces and ink.
const EMAIL_CANVAS_LIGHT = ['bg-2', 'bg-3', 'panel', 'line', 'line-2', 'ink', 'ink-2', 'ink-3', 'ink-4'];

const cssBlock = (selector: string, theme: Theme, keys = Object.keys(theme)) =>
  `${selector} {\n${keys.map((key) => `  --${key}: ${theme[key]};`).join('\n')}\n}`;

const css = [
  `/* ${HEADER} */`,
  cssBlock(':root', tokens.light),
  cssBlock('.dark', tokens.dark),
  cssBlock('.email-canvas-light', tokens.light, EMAIL_CANVAS_LIGHT),
].join('\n\n');

const hex = (value: string) => {
  const color = parse(value);
  if (!color) throw new Error(`Invalid colour ${value}`);
  return `0x${formatHex(color).slice(1).toUpperCase()}`;
};
const camel = (key: string) => key.replace(/-(\w)/g, (_, char: string) => char.toUpperCase());
const keys = Object.keys(tokens.light);
const swiftTheme = (name: string, dark: boolean, theme: Theme) =>
  `    static let ${name} = Palette(\n        dark: ${dark},\n${keys
    .map((key) => `        ${camel(key)}: Color(hex: ${hex(theme[key])})`)
    .join(',\n')}\n    )`;

const swift = `// ${HEADER}
import SwiftUI

struct Palette: Equatable {
    let dark: Bool
    let ${keys.map(camel).join(', ')}: Color

${swiftTheme('light', false, tokens.light)}

${swiftTheme('dark', true, tokens.dark)}

    /// Every drop shadow.
    static let shadow = Color(hex: ${hex(tokens.shadow)})
}
`;

const cssHex = (value: string) => {
  const color = parse(value);
  if (!color) throw new Error(`Invalid colour ${value}`);
  return formatHex(color);
};
// The core hands these out or writes them into mail, so both UIs show the same.
const rust = `// ${HEADER}

/// Label chip colours, given to an account's labels in turn so each looks different.
pub const LABEL_COLORS: [&str; ${tokens.labels.length}] = [
${tokens.labels.map((value) => `    "${cssHex(value)}",`).join('\n')}
];

/// Text and links in plain mail; the composers use the same tokens. Light, then dark.
pub const MAIL_INK: [&str; 2] = ["${cssHex(tokens.light['mail-ink']!)}", "${cssHex(tokens.dark['mail-ink']!)}"];
pub const MAIL_LINK: [&str; 2] = ["${cssHex(tokens.light['mail-link']!)}", "${cssHex(tokens.dark['mail-link']!)}"];
`;

const outputs = {
  'packages/ui/src/tokens.css': `${css}\n`,
  'native/apps/macos/Bolty/Support/Palette.swift': swift,
  'native/crates/bolty-model/src/label_colors.rs': rust,
};

const check = process.argv.includes('--check');
let stale = false;
for (const [path, content] of Object.entries(outputs)) {
  const file = resolve(root, path);
  if (!check) {
    writeFileSync(file, content);
    continue;
  }
  let current = '';
  try {
    current = readFileSync(file, 'utf8');
  } catch {}
  if (current !== content) {
    console.error(`${path} is stale; run \`bun run tokens\`.`);
    stale = true;
  }
}
if (stale) process.exit(1);
