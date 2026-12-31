// The feature grid. Each card acts itself out once when it comes into view, again on hover,
// and hands over to the visitor as soon as they touch it.
const $ = <T extends Element = HTMLElement>(selector: string, root: ParentNode = document) => root.querySelector<T>(selector)!;
const $$ = <T extends Element = HTMLElement>(selector: string, root: ParentNode = document) => [...root.querySelectorAll<T>(selector)];

const still = matchMedia('(prefers-reduced-motion: reduce)');

type Wait = (ms: number) => Promise<void>;
const acts = new Map<Element, { play: () => Promise<void> }>();
// `scene` gets a `wait` that never returns once a newer run, or the visitor, has taken over.
const act = (selector: string, scene: (card: HTMLElement, wait: Wait) => Promise<void>) => {
  const card = $(selector);
  let run = 0;
  const state = {
    busy: false,
    held: false,
    stop: () => { run++; state.busy = false; },
    play: async () => {
      const mine = ++run;
      state.busy = true;
      await scene(card, (ms) => new Promise<void>((next) => setTimeout(() => mine === run && next(), still.matches ? 0 : ms)));
      state.busy = false;
    },
  };
  acts.set(card, state);
  card.addEventListener('pointerenter', (event) => event.pointerType === 'mouse' && !state.busy && !state.held && state.play());
  return state;
};
const choose = (buttons: Element[], chosen: Element | null) => buttons.forEach((button) => button.setAttribute('aria-pressed', String(button === chosen)));
// ---- command palette ----
{
  const commands = ['Reply', 'Archive', 'Snooze…', 'New email', 'Search', 'Mark as unread', 'Add or remove label…', 'Go to Snoozed', 'Go to Sent', 'Invoice 0217 is paid', 'Cover proofs, round two', 'Sunday lunch?'];
  const people: Record<string, string> = { 'Cover proofs, round two': 'tomas eklund', 'Sunday lunch?': 'salma haddad', 'Invoice 0217 is paid': 'ledgerwell' };
  const input = $<HTMLInputElement>('.cmd input');
  const list = $('.cmd ul');
  const show = () => {
    const typed = input.value.trim().toLowerCase();
    const found = commands.filter((name) => `${name} ${people[name] ?? ''}`.toLowerCase().includes(typed)).slice(0, 3);
    list.replaceChildren(...(found.length ? found : [`Search all mail for “${input.value.trim()}”`]).map((name) => {
      const row = document.createElement('li');
      row.textContent = name;
      return row;
    }));
  };
  const lines = ['snoo', 'arch', 'tomas'];
  let turn = 0;
  const palette = act('.cmd', async (_, wait) => {
    input.value = '';
    show();
    await wait(700);
    for (const letter of lines[turn++ % lines.length]!) { input.value += letter; show(); await wait(140); }
    await wait(800);
    list.firstElementChild!.classList.add('ran');
    await wait(900);
    list.firstElementChild!.classList.remove('ran');
  });
  input.addEventListener('focus', () => { palette.stop(); palette.held = true; input.select(); });
  input.addEventListener('blur', () => { palette.held = false; });
  input.addEventListener('input', show);
  input.addEventListener('keydown', (event) => event.key === 'Enter' && list.firstElementChild!.classList.add('ran'));
  show();
}

// ---- Tab ----
{
  const said = $('.tab .said');
  const ghost = $('.tab .ghost');
  const key = $('.tab button');
  const start = 'The lighter b';
  const rest = ['lue is the one.', ' Please hold Thursday’s slot.'];
  let at = 0;
  const accept = () => { said.textContent += ghost.textContent; ghost.textContent = rest[++at] ?? ''; };
  const tabs = act('.tab', async (_, wait) => {
    at = 0;
    said.textContent = ghost.textContent = '';
    for (const letter of start) { said.textContent += letter; await wait(60); }
    ghost.textContent = rest[0]!;
    await wait(1300);
    key.classList.add('down');
    accept();
    await wait(240);
    key.classList.remove('down');
  });
  key.addEventListener('click', () => {
    if (tabs.busy && !ghost.textContent) return;
    tabs.stop();
    tabs.held = true;
    key.classList.remove('down');
    if (ghost.textContent) accept();
    else tabs.play();
  });
  $('.tab').addEventListener('pointerleave', () => { tabs.held = false; });
}

// ---- snooze: the sun goes down, and comes up on the day you picked ----
{
  const times: [string, string, number][] = [['1:24 PM', 'Later today', 105], ['6:00 PM', 'This evening', 163], ['8:00 AM', 'Tomorrow', 385]];
  const [time, day] = [$('.when b'), $('.when span')];
  let at = 0;
  const next = () => {
    const turn = Math.floor(++at / times.length) * 360;
    const [clock, name, angle] = times[at % times.length]!;
    $('.sun').style.setProperty('--turn', `${turn + angle}deg`);
    [time.textContent, day.textContent] = [clock, name];
  };
  const naps = act('.snooze', async (_, wait) => { await wait(900); next(); await wait(1900); next(); await wait(1200); });
  $('.snooze .art').addEventListener('click', () => { naps.stop(); naps.held = true; next(); });
  $('.snooze').addEventListener('pointerleave', () => { naps.held = false; });
}

// ---- undo ----
{
  const pill = $('.pill');
  const [status, button] = [$('span', pill), $('button', pill)];
  const undo = act('.undo', async (_, wait) => {
    status.textContent = 'Email sent';
    button.textContent = 'Undo';
    pill.classList.remove('going');
    void pill.offsetWidth;
    pill.classList.add('going');
    await wait(5000);
  });
  button.addEventListener('click', () => {
    if (button.textContent !== 'Undo') return undo.play();
    undo.stop();
    pill.classList.remove('going');
    status.textContent = 'Back in drafts';
    button.textContent = 'Send';
  });
  $('.undo').addEventListener('pointerleave', () => { undo.held = false; });
  button.addEventListener('pointerdown', () => { undo.held = true; });
}

// ---- follow up ----
act('.follow', async (card, wait) => {
  card.classList.remove('go');
  void card.offsetWidth;
  card.classList.add('go');
  await wait(3200);
});

// ---- accounts ----
{
  const card = $('.accounts .art');
  const slabs = $$('button', card);
  const accounts = act('.accounts', async (_, wait) => { card.classList.remove('one'); await wait(700); card.classList.add('one'); await wait(900); });
  slabs.forEach((slab) => slab.addEventListener('click', () => {
    accounts.stop();
    accounts.held = true;
    card.classList.add('one');
    choose(slabs, slab.getAttribute('aria-pressed') === 'true' ? null : slab);
  }));
}

// ---- search ----
{
  const ops = $$('.ops button');
  const rows = $$('.rows li');
  const press = (op: HTMLElement, on: boolean) => {
    op.setAttribute('aria-pressed', String(on));
    const wanted = ops.filter((other) => other.getAttribute('aria-pressed') === 'true').map((other) => other.dataset.find!);
    for (const row of rows) {
      const hit = wanted.every((want) => row.dataset.has!.includes(want));
      row.classList.toggle('hit', hit && wanted.length > 0);
      row.classList.toggle('out', !hit);
    }
  };
  const finding = act('.find', async (_, wait) => {
    ops.forEach((op) => press(op, false));
    await wait(800);
    press(ops[0]!, true);
    await wait(1300);
    press(ops[1]!, true);
    await wait(900);
  });
  ops.forEach((op) => op.addEventListener('click', () => { finding.stop(); finding.held = true; press(op, op.getAttribute('aria-pressed') !== 'true'); }));
}

// ---- agents ----
{
  const reach = act('.agent', async (card, wait) => { card.classList.remove('go'); void card.offsetWidth; card.classList.add('go'); await wait(1700); });
  const send = $('.agent [role="switch"]');
  send.addEventListener('click', () => { reach.held = true; send.setAttribute('aria-checked', String(send.getAttribute('aria-checked') !== 'true')); });
}

const seen = new IntersectionObserver((entries) => {
  for (const { target, isIntersecting } of entries) if (isIntersecting) { seen.unobserve(target); acts.get(target)!.play(); }
}, { threshold: 0.55 });
for (const card of acts.keys()) seen.observe(card);
