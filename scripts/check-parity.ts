#!/usr/bin/env bun
// UI parity gate (design/parity.json). Keeps the extension and macOS UIs changing together.
//
//   bun scripts/check-parity.ts                 manifest covers every UI file (run by `bun run test`)
//   bun scripts/check-parity.ts --worktree      + uncommitted changes touch both sides of each pair
//   bun scripts/check-parity.ts --range A..B    + every commit in A..B does (CI)
//   bun scripts/check-parity.ts --hook          Claude Code Stop hook: uncommitted changes (CI covers commits)
//
// A commit that is one-sided on purpose ends its subject with "(extension only)" or "(macOS only)".
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const ROOT = join(import.meta.dir, '..');
const EXT = 'packages/ui/src/';
const MAC = 'native/apps/macos/Bolty/';
// Each side's asset folder (macOS catalog, extension assets/) counts as one file.
const ASSETS = 'Resources/Assets.xcassets';
const EXT_ASSETS = 'assets';
const WAIVER = /\((extension|macOS) only\)\s*$/i;

type Side = 'extension' | 'macos';
interface Manifest {
  pairs: Record<string, Record<Side, string[]>>;
  extensionOnly: Record<string, string>;
  macosOnly: Record<string, string>;
}

const manifest: Manifest = JSON.parse(readFileSync(join(ROOT, 'design/parity.json'), 'utf8'));

function git(...args: string[]): string[] {
  return execFileSync('git', args, { cwd: ROOT, encoding: 'utf8' }).split('\n').filter(Boolean);
}

function sideOf(path: string): Side | null {
  if (path.startsWith(`${EXT}${EXT_ASSETS}/`)) return 'extension';
  if (path.startsWith(EXT) && /\.(svelte|ts|css)$/.test(path) && !path.endsWith('.test.ts')) return 'extension';
  if (path.startsWith(MAC) && (path.endsWith('.swift') || path.startsWith(`${MAC}${ASSETS}/`))) return 'macos';
  return null;
}

function rel(path: string, side: Side) {
  const file = path.slice((side === 'extension' ? EXT : MAC).length);
  if (file.startsWith(`${ASSETS}/`)) return ASSETS;
  return file.startsWith(`${EXT_ASSETS}/`) ? EXT_ASSETS : file;
}

// file (relative to its side's root) -> pair name, or null when platform-only
const owner = new Map<string, string | null>();
const problems: string[] = [];

function claim(side: Side, file: string, pair: string | null) {
  const key = `${side}:${file}`;
  if (owner.has(key)) problems.push(`${file} is listed more than once in design/parity.json`);
  owner.set(key, pair);
  if (!existsSync(join(ROOT, side === 'extension' ? EXT : MAC, file))) {
    problems.push(`${file} is listed in design/parity.json but does not exist`);
  }
}

for (const [name, sides] of Object.entries(manifest.pairs)) {
  for (const file of sides.extension) claim('extension', file, name);
  for (const file of sides.macos) claim('macos', file, name);
}
for (const file of Object.keys(manifest.extensionOnly)) claim('extension', file, null);
for (const file of Object.keys(manifest.macosOnly)) claim('macos', file, null);

const onDisk = [...git('ls-files', EXT, MAC), ...git('ls-files', '--others', '--exclude-standard', EXT, MAC)];
for (const path of onDisk) {
  const side = sideOf(path);
  if (side && existsSync(join(ROOT, path)) && !owner.has(`${side}:${rel(path, side)}`)) {
    problems.push(`${path} is not in design/parity.json: add it to a pair, or to ${side}Only with the reason`);
  }
}

/** Pairs touched on only one side by `paths`, as readable lines. */
function oneSided(paths: string[]): string[] {
  const touched = new Map<string, Record<Side, string[]>>();
  for (const path of paths) {
    const side = sideOf(path);
    if (!side) continue;
    const pair = owner.get(`${side}:${rel(path, side)}`);
    if (!pair) continue;
    const entry = touched.get(pair) ?? { extension: [], macos: [] };
    entry[side].push(rel(path, side));
    touched.set(pair, entry);
  }
  const out: string[] = [];
  for (const [pair, sides] of touched) {
    if (sides.extension.length && !sides.macos.length) {
      out.push(`"${pair}": extension changed (${sides.extension.join(', ')}), macOS did not (${manifest.pairs[pair]!.macos.join(', ')})`);
    } else if (sides.macos.length && !sides.extension.length) {
      out.push(`"${pair}": macOS changed (${sides.macos.join(', ')}), extension did not (${manifest.pairs[pair]!.extension.join(', ')})`);
    }
  }
  return out;
}

function worktreeViolations(): string[] {
  return oneSided([...git('diff', '--name-only', 'HEAD'), ...git('ls-files', '--others', '--exclude-standard', EXT, MAC)]);
}

function rangeViolations(range: string): string[] {
  const out: string[] = [];
  for (const sha of git('rev-list', '--no-merges', range)) {
    const subject = git('log', '-1', '--format=%s', sha)[0] ?? '';
    if (WAIVER.test(subject)) continue;
    for (const line of oneSided(git('diff-tree', '--no-commit-id', '--name-only', '-r', sha))) {
      out.push(`${sha.slice(0, 7)} ${subject}\n    ${line}`);
    }
  }
  return out;
}

const HOW_TO_FIX =
  'Mirror the change in the other UI (AGENTS.md "UI Parity"). If it is genuinely platform-specific, ' +
  'say why in your summary and end the commit subject with "(extension only)" or "(macOS only)".';

const args = process.argv.slice(2);

if (args[0] === '--hook') {
  const input = JSON.parse(readFileSync(0, 'utf8') || '{}') as { stop_hook_active?: boolean; session_id?: string };
  // Block once per stop; the agent either mirrors the change or explains why not.
  if (input.stop_hook_active) process.exit(0);
  const issues = [...problems, ...worktreeViolations()];
  // Once explained, the same issues don't block again this session; a new one-sided pair does.
  const seen = join(git('rev-parse', '--absolute-git-dir')[0]!, `parity-hook-${input.session_id ?? 'none'}`);
  const fingerprint = issues.join('\n');
  if (issues.length && (!existsSync(seen) || readFileSync(seen, 'utf8') !== fingerprint)) {
    writeFileSync(seen, fingerprint);
    console.log(JSON.stringify({ decision: 'block', reason: `UI parity check:\n${fingerprint}\n${HOW_TO_FIX}` }));
  }
  process.exit(0);
}

const violations =
  args[0] === '--worktree' ? worktreeViolations() : args[0] === '--range' && args[1] ? rangeViolations(args[1]) : [];

if (problems.length) console.error(`parity manifest:\n  ${problems.join('\n  ')}`);
if (violations.length) console.error(`one-sided UI changes:\n  ${violations.join('\n  ')}\n${HOW_TO_FIX}`);
if (problems.length || violations.length) process.exit(1);
console.log('parity check passed');
