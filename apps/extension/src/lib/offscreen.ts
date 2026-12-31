let creating: Promise<void> | null = null;
let restarting: Promise<void> | null = null;

async function hasOffscreenDocument() {
  // An extension has at most one offscreen document, so any such context is ours.
  const contexts = await chrome.runtime.getContexts({ contextTypes: [chrome.runtime.ContextType.OFFSCREEN_DOCUMENT] });
  return contexts.length > 0;
}

async function createOffscreenDocument() {
  if (await hasOffscreenDocument()) {
    return;
  }

  creating ??= chrome.offscreen
    .createDocument({
      url: '/offscreen.html',
      reasons: [chrome.offscreen.Reason.WORKERS, chrome.offscreen.Reason.AUDIO_PLAYBACK],
      justification: 'Run the Bolty mail engine and its SQLite database in a worker, and play the new-mail sound.',
    })
    .catch(async (error: unknown) => {
      if (!(await hasOffscreenDocument())) {
        throw error;
      }
    })
    .finally(() => {
      creating = null;
    });
  await creating;
}

/** `restart` replaces a document that exists but never answers (e.g. a failed or interrupted load). */
export async function ensureOffscreenDocument(restart = false) {
  if (restart) {
    // Callers that time out together share one restart instead of closing each other's new document.
    restarting ??= chrome.offscreen
      .closeDocument()
      .catch(() => undefined)
      .then(createOffscreenDocument)
      .finally(() => {
        restarting = null;
      });
  }
  await restarting;
  await createOffscreenDocument();
}
