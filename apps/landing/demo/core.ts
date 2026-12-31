// An in-memory stand-in for Bolty's engine, so the real interface runs without a Gmail account.
import { ACCOUNTS, CONVERSATIONS, ENDINGS, LABELS, ME, SNIPPETS, type Conversation } from './mail';
import rendered from './rendered.json';

type Any = any;
const MIN = 60_000;
export const now = () => Date.now();
const START = now();
const listeners = new Set<(event: Any) => void>();
export const onCoreEvent = (listener: (event: Any) => void) => (listeners.add(listener), () => listeners.delete(listener));
export const emit = (event: Any) => queueMicrotask(() => listeners.forEach((listener) => listener(event)));

const parts = (raw: string) => {
  const match = /^\s*"?(.*?)"?\s*<([^>]+)>\s*$/.exec(raw ?? '');
  const full = match ? match[1]! : '';
  return { full_name: full, first_name: full.split(' ')[0] ?? '', email: match ? match[2]! : (raw ?? '').trim() };
};
const split = (value: string) => value.split(/[,;]/).map((part) => part.trim()).filter(Boolean);
const own = new Set(ACCOUNTS.map((account) => account.email));
const labelOf = new Map(LABELS.map((label) => [label.id, { ...label }]));

interface State { c: Conversation; unread: boolean; starred: boolean; archived: boolean; trash: boolean; spam: boolean; muted: boolean; snoozed?: number; kind?: string; labels: string[]; messages: Any[] }

function build(c: Conversation): State {
  const messages = c.mails.map((mail, i) => {
    const id = `${c.id}-${i}`;
    const text = mail.text ?? '';
    return {
      id, thread_id: c.id, account_id: c.account, from: mail.from, from_parts: parts(mail.from), to: mail.to ?? [], cc: mail.cc ?? [], bcc: [], reply_to: [],
      subject: c.subject, snippet: text.replace(/\s+/g, ' ').slice(0, 180), body_html: mail.html ?? '', body_text: text, has_html: Boolean(mail.html),
      received_at: START - mail.min * MIN, unread: Boolean(c.unread) && i === c.mails.length - 1, label_ids: [],
      attachments: (mail.files ?? []).map((file, n) => ({ id: `${id}-f${n}`, account_id: c.account, message_id: id, filename: file.name, mime_type: file.mime, size: file.size, attachment_id: `${id}-f${n}`, content_id: undefined, inline: false })),
      message_id_header: `<${id}@demo.example>`, in_reply_to: undefined, references: undefined, views: mail.views,
    };
  });
  return { c, unread: !!c.unread, starred: !!c.starred, archived: !!c.archived, trash: false, spam: false, muted: false, snoozed: c.snoozed ? START + c.snoozed * MIN : undefined, kind: c.snoozed ? 'snooze' : undefined, labels: [...(c.labels ?? [])], messages };
}

const states = new Map(CONVERSATIONS.map((c) => [c.id, build(c)]));
let settings: Any = { theme: 'light', sender_avatars: true, autocomplete: true, notifications: false, undo_send: '10', block_trackers: true, track_opens: true };
let recents = ['from:tomas has:attachment', 'label:print', 'window seat'];
const drafts = new Map<string, Any>();
const sending = new Map<string, ReturnType<typeof setTimeout>>();
let order = ACCOUNTS.map((account) => account.id);
let seq = 0;

function summary(s: State): Any {
  const last = s.messages.at(-1);
  const others = s.messages.filter((m) => !own.has(m.from_parts.email));
  const lead = (others.at(-1) ?? last) as Any;
  const senders = [...new Map(s.messages.map((m) => [m.from_parts.email, m.from_parts])).values()];
  const pending = [...drafts.values()].find((d) => d.thread_id === s.c.id && d.status === 'local' && (d.body_text ?? '').trim());
  return {
    id: s.c.id, account_id: s.c.account, subject: s.c.subject, snippet: last.snippet,
    participants: [lead.from, ...s.messages.filter((m) => m.from !== lead.from).map((m) => m.from)], sender: lead.from_parts, senders,
    unread: s.unread, starred: s.starred, archived: s.archived, last_message_at: last.received_at,
    has_attachments: s.messages.some((m) => m.attachments.length), label_ids: [...s.labels],
    labels: s.labels.map((id) => labelOf.get(id)).filter(Boolean).map((l: Any) => ({ name: l.name, color: l.color })),
    sent: own.has(last.from_parts.email), draft: Boolean(pending), draft_to: pending ? parts(pending.to[0] ?? '').first_name : undefined,
    spam: s.spam, trash: s.trash, muted: s.muted, snoozed_until: s.snoozed, snooze_kind: s.kind, message_count: s.messages.length, draft_id: undefined,
  };
}

function inMailbox(s: State, box: string) {
  if (box === 'trash') return s.trash;
  if (box === 'spam') return s.spam;
  if (s.trash || s.spam) return false;
  if (box === 'inbox') return !s.archived && !s.snoozed;
  if (box === 'starred') return s.starred;
  if (box === 'snoozed') return Boolean(s.snoozed);
  if (box === 'sent') return s.messages.some((m) => own.has(m.from_parts.email));
  if (box === 'archive') return s.archived;
  if (box === 'drafts') return false;
  return true;
}

function matches(s: State, query: string) {
  const text = s.messages.map((m) => `${m.from} ${m.to.join(' ')} ${m.body_text}`).join(' ').toLowerCase() + ' ' + s.c.subject.toLowerCase();
  return (query.toLowerCase().match(/(?:[^\s"]+|"[^"]*")+/g) ?? []).every((token) => {
    const [, op, raw] = /^(from|to|subject|label|is|has|before|after|in):(.+)$/.exec(token) ?? [];
    const value = (raw ?? '').replace(/"/g, '');
    if (op === 'from') return s.messages.some((m) => m.from.toLowerCase().includes(value));
    if (op === 'to') return s.messages.some((m) => m.to.join(' ').toLowerCase().includes(value));
    if (op === 'subject') return s.c.subject.toLowerCase().includes(value);
    if (op === 'label') return s.labels.some((id) => labelOf.get(id)?.name.toLowerCase().startsWith(value));
    if (op === 'has') return s.messages.some((m) => m.attachments.length);
    if (op === 'is') return value === 'unread' ? s.unread : value === 'read' ? !s.unread : value === 'starred' ? s.starred : value === 'snoozed' ? Boolean(s.snoozed) : true;
    if (op === 'before' || op === 'after') {
      const at = Date.parse(value.replaceAll('/', '-'));
      const last = s.messages.at(-1).received_at;
      return Number.isNaN(at) || (op === 'before' ? last < at : last >= at);
    }
    return text.includes(token.replace(/"/g, ''));
  });
}

const at = (days: number, hour: number) => {
  const date = new Date(now());
  date.setDate(date.getDate() + days);
  date.setHours(hour, 0, 0, 0);
  return date.getTime();
};
function snoozeOptions() {
  const day = new Date(now()).getDay();
  const out = [{ id: 'later-today', label: 'Later today', wake_at: now() + 180 * MIN }];
  if (at(0, 18) > now() + 30 * MIN) out.push({ id: 'this-evening', label: 'This evening', wake_at: at(0, 18) });
  out.push({ id: 'tomorrow', label: 'Tomorrow', wake_at: at(1, 8) });
  const saturday = (6 - day + 7) % 7 || 7;
  if (saturday > 1) out.push({ id: 'this-weekend', label: 'This weekend', wake_at: at(saturday, 8) });
  out.push({ id: 'next-week', label: 'Next week', wake_at: at((1 - day + 7) % 7 || 7, 8) }, { id: 'in-a-month', label: 'In a month', wake_at: at(30, 8) });
  return out;
}
function parseWhen(text: string): number | undefined {
  const value = text.trim().toLowerCase();
  const span = /^(\d+)\s*(m|min|minutes?|h|hours?|d|days?|w|weeks?)$/.exec(value);
  if (span) return now() + Number(span[1]) * (span[2]![0] === 'm' ? MIN : span[2]![0] === 'h' ? 60 * MIN : span[2]![0] === 'd' ? 1440 * MIN : 10080 * MIN);
  const clock = /^(tomorrow\s+)?(?:at\s+)?(\d{1,2})(?::(\d\d))?\s*(am|pm)$/.exec(value);
  if (clock) {
    const date = new Date(at(clock[1] ? 1 : 0, (Number(clock[2]) % 12) + (clock[4] === 'pm' ? 12 : 0)));
    date.setMinutes(Number(clock[3] ?? 0));
    if (date.getTime() < now()) date.setDate(date.getDate() + 1);
    return date.getTime();
  }
  if (value === 'tomorrow') return at(1, 8);
  const days = ['sunday', 'monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday'];
  const index = value.length >= 3 ? days.findIndex((day) => day.startsWith(value)) : -1;
  if (index >= 0) return at((index - new Date(now()).getDay() + 7) % 7 || 7, 8);
  const date = new Date(`${value} ${new Date(now()).getFullYear()} 08:00`);
  return Number.isNaN(date.getTime()) || value.length < 4 ? undefined : date.getTime();
}

const changed = (account: string, ids: string[]) => {
  emit({ type: 'ThreadsChanged', account_id: account, thread_ids: ids });
  emit({ type: 'MailboxesChanged' });
  emit({ type: 'AccountsChanged' });
};

function perform(account: string, ids: string[], action: Any) {
  for (const id of ids) {
    const s = states.get(id);
    if (!s) continue;
    if (action === 'Archive') { s.archived = true; s.snoozed = undefined; }
    else if (action === 'MoveToInbox') { s.archived = false; s.trash = false; s.spam = false; s.snoozed = undefined; }
    else if (action === 'Star') s.starred = true;
    else if (action === 'Unstar') s.starred = false;
    else if (action === 'MarkRead' || action === 'MarkUnread') { s.unread = action === 'MarkUnread'; s.messages.at(-1).unread = s.unread; }
    else if (action === 'Trash') s.trash = true;
    else if (action === 'Restore') s.trash = false;
    else if (action === 'Spam') s.spam = true;
    else if (action === 'NotSpam') s.spam = false;
    else if (action === 'Mute') { s.muted = true; s.archived = true; }
    else if (action === 'Unmute') s.muted = false;
    else if (action.AddLabels) s.labels = [...new Set([...s.labels, ...action.AddLabels.label_ids])];
    else if (action.RemoveLabels) s.labels = s.labels.filter((label) => !action.RemoveLabels.label_ids.includes(label));
  }
  changed(account, ids);
}

function mailboxes(accounts: string[]) {
  const inScope = [...states.values()].filter((s) => !accounts?.length || accounts.includes(s.c.account));
  const box = (id: string, name: string) => {
    const rows = inScope.filter((s) => inMailbox(s, id));
    return { id, name, system: id, label_refs: [], unread_count: rows.filter((s) => s.unread).length, total_count: rows.length };
  };
  return [
    box('inbox', 'Inbox'), box('starred', 'Starred'), box('snoozed', 'Snoozed'), box('sent', 'Sent'), box('drafts', 'Drafts'), box('all', 'All Mail'), box('spam', 'Spam'), box('trash', 'Trash'),
    ...[...labelOf.values()].map((label) => ({ id: `label:${label.name}`, name: label.name, system: undefined, label_refs: [{ account_id: label.account, label_id: label.id }], unread_count: 0, total_count: 1 })),
  ];
}

const newDraft = (account: string, patch: Any = {}) => {
  const draft = { id: `draft-${++seq}`, account_id: account, thread_id: undefined, to: [], cc: [], bcc: [], subject: '', body_html: '', body_text: '', quoted_html: undefined, quoted_text: undefined, in_reply_to: undefined, references: undefined, attachments: [], status: 'local', last_error: undefined, scheduled_at: undefined, created_at: now(), updated_at: now(), ...patch };
  drafts.set(draft.id, draft);
  return draft;
};
const htmlOf = (text: string) => text.split('\n').map((line) => `<div>${line.replace(/&/g, '&amp;').replace(/</g, '&lt;') || '<br>'}</div>`).join('');
const textOf = (html: string) => { const el = document.createElement('div'); el.innerHTML = html.replace(/<\/div>/g, '\n</div>').replace(/<br>/g, ''); return el.textContent!.trimEnd(); };

function compose(account: string, mode: string, threadId?: string) {
  const s = threadId ? states.get(threadId) : undefined;
  if (!s) return newDraft(account);
  const last = s.messages.at(-1);
  const theirs = [...s.messages].reverse().find((m) => !own.has(m.from_parts.email)) ?? last;
  if (mode === 'Forward') return newDraft(account, { subject: `Fwd: ${s.c.subject}`, thread_id: threadId, quoted_text: last.body_text, quoted_html: htmlOf(last.body_text) });
  const cc = mode === 'ReplyAll' ? [...last.to, ...last.cc].filter((raw: string) => !own.has(parts(raw).email)) : [];
  return newDraft(account, { subject: `Re: ${s.c.subject.replace(/^Re: /, '')}`, thread_id: threadId, to: [theirs.from], cc, quoted_text: last.body_text, quoted_html: htmlOf(last.body_text) });
}

function deliver(draft: Any) {
  sending.delete(draft.id);
  drafts.delete(draft.id);
  const from = `${ME} <${ACCOUNTS.find((a) => a.id === draft.account_id)!.email}>`;
  const text = draft.body_html ? textOf(draft.body_html) : draft.body_text;
  const mail = { from, to: draft.to, cc: draft.cc, min: (START - now()) / MIN, text };
  if (draft.thread_id && states.has(draft.thread_id)) {
    const s = states.get(draft.thread_id)!;
    const [message] = build({ ...s.c, mails: [mail] }).messages;
    s.messages.push({ ...message, id: `${s.c.id}-${s.messages.length}`, unread: false });
    changed(draft.account_id, [draft.thread_id]);
  } else {
    const id = `sent-${++seq}`;
    states.set(id, build({ id, account: draft.account_id, subject: draft.subject || '(no subject)', archived: true, mails: [mail] }));
    changed(draft.account_id, [id]);
  }
  emit({ type: 'DraftsChanged' });
}

const contacts = () => {
  const all = new Map<string, Any>();
  for (const s of states.values()) for (const m of s.messages) if (m.from_parts.full_name && !own.has(m.from_parts.email)) all.set(m.from_parts.email, { name: m.from_parts.full_name, email: m.from_parts.email });
  return [...all.values()];
};

const escape = (text: string) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;');
/** Mail that ships with the demo was rendered by Bolty's own engine at build time; anything written here is plain text in the same frame. */
function renderEmail(html: string, text: string, _hasHtml: boolean, options: Any) {
  const table = rendered as Any;
  const key = `${options.appearance}:${options.block_trackers !== false}`;
  const found = table[key]?.[html || text];
  const base = found ?? { ...table[key][table.sample], document: table[key][table.sample].document.replace(table.sampleMark, escape(text).replace(/\n/g, '<br>')) };
  return { ...base, document: base.document.replaceAll('https://fonts.invalid/', options.font_base_url).replace('font-src ', 'font-src file: ') };
}

const handlers: Record<string, (...args: Any[]) => Any> = {
  accounts: () => order.map((id) => ACCOUNTS.find((a) => a.id === id)!).map((a) => ({ id: a.id, email: a.email, display_name: a.name, avatar_url: undefined, unread_count: [...states.values()].filter((s) => s.c.account === a.id && s.unread && inMailbox(s, 'inbox')).length, last_active_at: now(), needs_sign_in: false })),
  settings: () => settings,
  setSettings: (next) => { settings = { ...settings, ...next }; emit({ type: 'SettingsChanged' }); },
  mailboxes,
  syncStates: () => ACCOUNTS.map((a) => ({ account_id: a.id, status: 'idle', last_synced_at: now(), pending_operations: 0, last_error: undefined, live: true, bootstrap: undefined })),
  threads: ({ account_ids, mailbox, query }) => {
    const rows = [...states.values()]
      .filter((s) => !account_ids?.length || account_ids.includes(s.c.account))
      .filter((s) => (query ? !s.trash && !s.spam && matches(s, query) : inMailbox(s, mailbox)))
      .map(summary).sort((a, b) => b.last_message_at - a.last_message_at);
    return { threads: rows, next_cursor: undefined };
  },
  thread: (_account, id) => {
    const s = states.get(id);
    if (!s) return undefined;
    const name = (raw: string) => (own.has(parts(raw).email) ? 'me' : parts(raw).first_name || parts(raw).email);
    return {
      thread: summary(s), messages: s.messages, open_message_ids: [s.messages.at(-1).id], trashed_message_ids: [],
      header_lines: s.messages.map((m) => `${own.has(m.from_parts.email) ? 'Me' : m.from_parts.full_name} to ${[...m.to, ...m.cc].map(name).join(' & ')}`),
      views: s.messages.filter((m) => m.views).map((m) => ({ message_id: m.id, count: m.views, first_at: m.received_at + 12 * MIN, last_at: m.received_at + 95 * MIN })),
    };
  },
  threadDraft: (_account, id) => [...drafts.values()].find((d) => d.thread_id === id && d.status === 'local' && (d.body_text ?? '').trim()),
  drafts: () => [...drafts.values()].filter((d) => d.status === 'local' && ((d.body_text ?? '').trim() || d.subject || d.to.length)),
  draft: (id) => drafts.get(id),
  snippets: () => SNIPPETS.map((snippet, i) => ({ id: `s${i}`, account_id: 'work', ...snippet, created_at: START, updated_at: START })),
  signature: () => '',
  perform,
  compose,
  composePasted: (account, subject, text) => newDraft(account, { subject, body_text: text, body_html: htmlOf(text) }),
  composeMailto: (account, url) => newDraft(account, { to: [url.replace(/^mailto:/, '').split('?')[0]] }),
  saveDraft: (draft) => { const next = { ...draft, updated_at: now() }; drafts.set(draft.id, next); emit({ type: 'DraftsChanged' }); return next; },
  closeDraft: (draft, edited) => {
    if (edited || (draft.body_text ?? '').trim()) drafts.set(draft.id, draft); else drafts.delete(draft.id);
    emit({ type: 'DraftsChanged' });
    if (draft.thread_id) changed(draft.account_id, [draft.thread_id]);
  },
  deleteDraft: (id) => { drafts.delete(id); emit({ type: 'DraftsChanged' }); },
  sendDraft: (draft, delay) => {
    const next = { ...draft, status: 'scheduled', scheduled_at: now() + delay };
    drafts.set(draft.id, next);
    sending.set(draft.id, setTimeout(() => deliver(next), Math.min(delay, 2 ** 31 - 1)));
    emit({ type: 'DraftsChanged' });
    return next;
  },
  cancelSend: (id) => {
    if (!sending.has(id)) return undefined;
    clearTimeout(sending.get(id));
    sending.delete(id);
    const draft = { ...drafts.get(id), status: 'local', scheduled_at: undefined };
    drafts.set(id, draft);
    return draft;
  },
  addAttachment: (name, mime, bytes) => ({ filename: name, mime_type: mime, size: bytes.length, blob_id: `blob-${++seq}`, source: undefined }),
  // The demo's files that can be previewed are all PDFs.
  attachment: () => {
    const text = 'BT /F1 24 Tf 72 700 Td (This is a demo file.) Tj ET';
    return new TextEncoder().encode(
      `%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj
4 0 obj<</Length ${text.length}>>stream
${text}
endstream endobj
5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj
trailer<</Root 1 0 R>>
%%EOF`,
    );
  },
  complete: ({ text }) => {
    const line = text.slice(Math.max(text.lastIndexOf('\n'), text.search(/[^.!?]*$/) - 1) + 1).trimStart();
    if (line.length < 6) return undefined;
    const ending = ENDINGS.find((e) => e.toLowerCase().startsWith(line.toLowerCase()) && e.length > line.length);
    return ending?.slice(line.length);
  },
  searchContacts: (query, limit) => contacts().filter((c) => `${c.name} ${c.email}`.toLowerCase().includes(query.toLowerCase().replace(/^from:/, ''))).slice(0, limit),
  recentSearches: () => recents,
  rememberSearch: (query) => { recents = [query, ...recents.filter((r) => r !== query)].slice(0, 8); },
  snoozeOptions,
  parseWhen,
  snooze: (account, id, wake, kind) => { const s = states.get(id)!; s.snoozed = wake; s.kind = kind; changed(account, [id]); },
  unsnooze: (account, id) => { const s = states.get(id)!; s.snoozed = undefined; changed(account, [id]); },
  senderLogo: () => null,
  renderEmail,
  splitRecipients: split,
  recipientParts: parts,
  renderSnippet: (body, v) => body.replaceAll('{{firstName}}', v.first_name || 'there').replaceAll('{{fullName}}', v.full_name).replaceAll('{{email}}', v.email).replaceAll('{{subject}}', v.subject),
  labels: () => [...labelOf.values()],
  createLabel: (account, name) => { const label = { id: `l${++seq}`, account, name, color: '#3f9fe8' }; labelOf.set(label.id, label); emit({ type: 'MailboxesChanged' }); return { id: label.id, account_id: account, name, system: false, color: label.color }; },
  setAccountOrder: (ids) => { order = ids; emit({ type: 'AccountsChanged' }); },
  copyThread: (_account, id) => { const text = states.get(id)!.messages.at(-1).body_text; return { text, html: htmlOf(text), subject: states.get(id)!.c.subject, draft_text: text }; },
  connectAccount: () => { throw Object.assign(new Error('Connecting Gmail needs the installed app.'), { name: 'Cancelled' }); },
  disconnectAccount: () => { throw new Error('This is the demo, so there’s nothing to sign out of.'); },
};

export async function callCore(method: string, args: unknown[]) {
  const handler = handlers[method];
  if (!handler) return undefined;
  // Copied both ways, like the real bridge, so the page never shares objects with the engine.
  const plain = method === 'addAttachment' ? args : args.map((arg) => (arg === undefined ? undefined : JSON.parse(JSON.stringify(arg))));
  const result = await handler(...plain);
  return result === undefined || result === null || result instanceof Uint8Array ? result : structuredClone(result);
}

export const demoSettings = (patch: Any) => { settings = { ...settings, ...patch }; emit({ type: 'SettingsChanged' }); };
