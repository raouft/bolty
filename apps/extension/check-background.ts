import { readFileSync } from 'node:fs';
import { createContext, runInContext } from 'node:vm';

// Answers any chrome.* access or call, so only the bundle's own startup code can throw.
function stub(): unknown {
  return new Proxy(() => undefined, {
    get: (_target, key) => {
      if (key === 'then') return undefined;
      if (key === 'matches') return ['https://app.boltymail.com/*'];
      return key === Symbol.toPrimitive ? () => '' : stub();
    },
    apply: () => stub(),
  });
}

/**
 * Starts the built background script without a DOM, as Chrome does. A script that throws here never
 * registers its worker: the extension installs but the engine never runs, and reloading it hangs.
 */
export function checkBackground(file: string) {
  const context = createContext({ chrome: stub(), console, URL, setTimeout: () => 0, addEventListener: () => undefined });
  try {
    runInContext(readFileSync(file, 'utf8'), context, { filename: file });
  } catch (error) {
    throw new Error(`background.js crashes when it starts as a service worker: ${String(error)}`, { cause: error });
  }
}
