// Bumps the extension version, commits, tags extension-vX.Y.Z and pushes; .github/workflows/release-extension.yml publishes the tag.
// Usage: bun run release:extension [patch|minor|major|X.Y.Z]   (X.Y.Z equal to the current version tags it without a bump)
import { $ } from 'bun';

const PKG = 'apps/extension/package.json';
const arg = process.argv[2] ?? 'patch';

const fail = (message: string): never => {
  console.error(message);
  process.exit(1);
};

if ((await $`git branch --show-current`.text()).trim() !== 'main') fail('Release from main.');
// CI builds the tag, so other uncommitted work never ships; only the version file must be clean.
if ((await $`git status --porcelain ${PKG}`.text()).trim()) fail(`${PKG} has uncommitted changes.`);
await $`git fetch -q origin main --tags`;
if ((await $`git rev-parse HEAD`.text()) !== (await $`git rev-parse origin/main`.text())) {
  fail('main differs from origin/main. Pull or push first.');
}

const pkg = await Bun.file(PKG).json();
const current: string = pkg.version;
const [major, minor, patch] = current.split('.').map(Number);
const next =
  arg === 'major' ? `${major + 1}.0.0`
  : arg === 'minor' ? `${major}.${minor + 1}.0`
  : arg === 'patch' ? `${major}.${minor}.${patch + 1}`
  : /^\d+\.\d+\.\d+$/.test(arg) ? arg
  : fail(`Unknown bump "${arg}". Use patch, minor, major or X.Y.Z.`);

const tag = `extension-v${next}`;
if ((await $`git tag -l ${tag}`.text()).trim()) fail(`${tag} already exists.`);

if (next !== current) {
  pkg.version = next;
  await Bun.write(PKG, `${JSON.stringify(pkg, null, 2)}\n`);
  await $`git add ${PKG}`;
  await $`git commit -q -m ${`Release extension ${next}`}`;
}
await $`git tag ${tag}`;
await $`git push -q --atomic origin main ${tag}`;
console.log(`Pushed ${tag}. GitHub Actions now uploads it to the Chrome Web Store for review.`);
