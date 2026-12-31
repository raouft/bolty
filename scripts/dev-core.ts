// `bun run dev` companion: rebuilds the wasm core whenever Rust in native/crates changes.
// The extension's dev server notices the new core and reloads the engine (apps/extension/wxt.config.ts).
import { spawn } from 'node:child_process';
import { watch } from 'node:fs';
import { resolve } from 'node:path';

const root = resolve(import.meta.dir, '..');
const crates = resolve(root, 'native/crates');
const script = resolve(root, 'native/scripts/build-wasm.sh');

let running = false;
let queued = false;
let timer: ReturnType<typeof setTimeout> | undefined;

function build() {
  if (running) {
    queued = true;
    return;
  }
  running = true;
  const started = Date.now();
  console.log('[core] building…');
  const child = spawn('bash', [script], { cwd: root, stdio: ['ignore', 'inherit', 'inherit'] });
  child.on('exit', (code) => {
    running = false;
    const secs = ((Date.now() - started) / 1000).toFixed(1);
    console.log(code === 0 ? `[core] built in ${secs}s` : `[core] build failed (exit ${code})`);
    if (queued) {
      queued = false;
      build();
    }
  });
}

watch(crates, { recursive: true }, (_event, file) => {
  if (!file || file.includes('target/') || !/(\.rs|Cargo\.toml)$/.test(file)) return;
  clearTimeout(timer);
  timer = setTimeout(build, 300);
});

// Catch Rust edits made while dev wasn't running; a no-op build takes a few seconds.
build();
