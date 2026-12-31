import { mount } from 'svelte';

import '../../../packages/ui/src/app.css';
import { setUiPlatform } from '../../../packages/ui/src/platform';
import {
  createShortcutController,
  createWorkspaceState,
  getToastState,
  insertSnippet,
  openThread,
  reloadOpenThread,
  SelectionState,
  undoSend,
  UndoState,
} from '../../../packages/ui/src/workspace';
import Harness from './Harness.svelte';

const nothing = () => undefined;
const calls: { method: string; args: unknown[] }[] = [];
/** What the test sets: the core's suggestion, and calls that fail or wait. */
const fake = {
  ghost: '',
  failing: new Set<string>(),
  waiting: null as Promise<void> | null,
  /** The thread as the core has it. */
  thread: null as unknown,
  sent: null as unknown,
  /** Contents of text attachments, by id; any other is a picture. */
  files: {} as Record<string, string>,
};

const split = (value: string) => value.split(/[,;]/).map((part) => part.trim()).filter(Boolean);

setUiPlatform({
  async callCore(method, args) {
    // Drafts arrive as Svelte proxies, which only JSON copies; file bytes aren't checked.
    calls.push({ method, args: method === 'addAttachment' ? args.slice(0, 2) : JSON.parse(JSON.stringify(args)) });
    if (fake.failing.has(method)) throw new Error(`${method} failed`);
    switch (method) {
      case 'complete':
        return fake.ghost || undefined;
      case 'splitRecipients':
        return split(args[0] as string);
      case 'recipientParts':
        return { first_name: '', full_name: '', email: args[0] };
      case 'searchContacts':
        return [];
      case 'renderEmail':
        return { document: `<!doctype html><base target="_blank">${args[0]}`, plain: false, canvas: 'Light', trackers: [] };
      case 'renderSnippet':
        return args[0];
      case 'attachment':
        if (fake.files[args[2] as string]) return new TextEncoder().encode(fake.files[args[2] as string]);
        return new Uint8Array(await (await fetch('data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7')).arrayBuffer());
      case 'addAttachment':
        await fake.waiting;
        return { filename: args[0], mime_type: args[1], size: (args[2] as Uint8Array).length, blob_id: `blob-${args[0]}` };
      case 'thread':
        return structuredClone(fake.thread);
      case 'threadDraft':
        return undefined;
      case 'cancelSend':
        return fake.sent;
      case 'sendDraft':
        return (fake.sent = structuredClone(calls.at(-1)!.args[0]));
      case 'saveDraft':
        return args[0];
      default:
        return [];
    }
  },
  onCoreEvent: () => nothing,
  openAppTab: async () => undefined,
  openBackgroundTab: (url) => void calls.push({ method: 'openBackgroundTab', args: [url] }),
  fontBaseUrl: '/',
  isDev: false,
  restartEngine: async () => undefined,
  onUpdateReady: () => nothing,
  applyUpdate: nothing,
});

/** What the palette ran. */
const ran: string[] = [];
const params = new URLSearchParams(location.search);
const ws = createWorkspaceState('app');
ws.accounts = [{ id: 'a', email: 'me@example.com', display_name: 'Me', needs_sign_in: false }] as never;

const open = (draft: Record<string, unknown>) => {
  ws.composer = {
    mode: params.has('inline') ? 'Reply' : 'New',
    draft: {
      id: 'd1', account_id: 'a', to: [], cc: [], bcc: [], subject: '', body_html: '', body_text: '',
      attachments: [], status: 'Local', created_at: 0, updated_at: 0, ...draft,
    },
  } as never;
  ws.workspaceSurface = 'compose';
};

const selection = new SelectionState();
const controller = createShortcutController({
  ws,
  selection,
  undo: new UndoState(),
  goView: nothing,
  backToList: nothing,
  toggleTheme: nothing,
  toggleAvatars: nothing,
  toggleAutocomplete: nothing,
});
window.addEventListener('keydown', controller.handleKeydown);
document.addEventListener('paste', controller.handlePaste);

Object.assign(window, {
  smoke: {
    ws,
    selection,
    calls,
    ran,
    fake,
    open,
    openThread,
    reloadOpenThread,
    undoSend: () => undoSend(ws),
    insertSnippet: (body: string) => insertSnippet(ws, { id: 's', name: 's', body } as never),
    draft: () => ws.composer && JSON.parse(JSON.stringify(ws.composer.draft)),
    toast: () => getToastState().current?.message ?? null,
  },
});

mount(Harness, { target: document.getElementById('app')!, props: { ws, inline: params.has('inline'), reader: params.has('reader'), email: params.get('email'), palette: params.has('palette'), ran } });
