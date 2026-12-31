import Lenis from 'lenis';

const $ = <T extends Element = HTMLElement>(selector: string, root: ParentNode = document) => root.querySelector<T>(selector)!;
const $$ = <T extends Element = HTMLElement>(selector: string, root: ParentNode = document) => [...root.querySelectorAll<T>(selector)];

// From this scroll position on, the nav takes this tone, and a backdrop where the page runs under it.
type Mark = [at: number, tone: string, over: boolean];

// TypeScript's DOM types don't have scroll-driven animations yet.
declare class ViewTimeline extends AnimationTimeline {
  constructor(options: { subject: Element; axis: 'block' });
}
interface ScrollAnimation extends KeyframeAnimationOptions {
  rangeStart: string;
  rangeEnd: string;
}

const root = document.documentElement;
const still = matchMedia('(prefers-reduced-motion: reduce)');
const phone = matchMedia('(max-width: 759px)');
const clamp = (value: number, low = 0, high = 1) => Math.min(high, Math.max(low, value));
const mix = (a: number, b: number, t: number) => a + (b - a) * t;
const smooth = (from: number, to: number, value: number) => { const t = clamp((value - from) / (to - from)); return t * t * (3 - 2 * t); };

const nav = $('.nav');
const stage = $('.stage');
const pin = $('.pin');
const hero = $('.hero');
const demo = $('#demo');
const keys = $('.keys');

// ---- scrolling ----
// Lenis evens out the wheel. Touch keeps the phone's own scrolling.
let lenis: Lenis | null = null;
const smoothen = () => {
  lenis?.destroy();
  lenis = still.matches ? null : new Lenis({ autoRaf: true, lerp: 0.13, anchors: true });
};
smoothen();
still.addEventListener('change', smoothen);

// ---- the stage ----
let vh = innerHeight;
let app = { width: 1280, height: 800, scale: 1, top: 84 };
let rest = 0;
let p = 0;
let frame = 0;
let marks: Mark[] = [];

// Where every moving part is when the stage is scrolled through by t, from 0 to 1.
const rising = (t: number) => smooth(0, 0.64, t);
const darkness = (t: number) => smooth(0.14, 0.5, t);
const layers: [string, (t: number) => Record<string, string | number>][] = [
  ['.sky', (t) => ({ transform: `translate3d(0, ${rising(t) * vh * 0.24}px, 0)` })],
  ['.hill', (t) => ({ transform: `translate3d(0, ${rising(t) * vh * 0.52}px, 0) scale(${mix(1.1, 1.3, rising(t))})` })],
  ['.rise', (t) => ({ transform: `translate3d(-50%, ${mix(rest, app.top, rising(t))}px, 0) scale(${mix(0.94, 1, rising(t))})` })],
  ['.hero', (t) => ({ opacity: 1 - smooth(0.02, 0.2, t), transform: `translate3d(0, ${-t * vh * 0.42}px, 0)` })],
  // Never quite zero: a layer that has already been drawn costs nothing when its turn comes.
  ['.dusk', (t) => ({ opacity: Math.max(0.01, darkness(t)) })],
  ['.hill .night', (t) => ({ opacity: Math.max(0.01, darkness(t)) })],
  ['.mist', (t) => ({ opacity: 1 - darkness(t) * 0.86 })],
  ['.after-dark', (t) => ({ opacity: Math.max(0.01, smooth(0.3, 0.44, t)) })],
  // The dark at the foot of the hill clears before the app is usable.
  ['.floor', (t) => ({ opacity: darkness(t) * (1 - smooth(0.42, 0.6, t)) })],
  ['.keys', (t) => ({ opacity: smooth(0.5, 0.64, t) })],
];
const parts = layers.map(([selector, at]) => [$(selector), at] as const);

// Where the browser can tie an animation to the scroll position, it runs the stage by itself.
const native = 'ViewTimeline' in window;
let running: Animation[] = [];
function rig() {
  running.forEach((animation) => animation.cancel());
  running = [];
  if (!native || still.matches) return paint();
  const steps = 64;
  const timeline = new ViewTimeline({ subject: stage, axis: 'block' });
  for (const [el, at] of parts) {
    el.removeAttribute('style');
    const frames = Array.from({ length: steps + 1 }, (_, i) => at(i / steps));
    running.push(el.animate(frames, { timeline, fill: 'both', rangeStart: 'contain 0%', rangeEnd: 'contain 100%' } as ScrollAnimation));
  }
  const slide = $('[data-drift]');
  running.push(slide.animate({ transform: ['translateX(90px)', 'none'] }, {
    timeline: new ViewTimeline({ subject: slide.parentElement!, axis: 'block' }), fill: 'both', easing: 'ease-out', rangeStart: 'cover 5%', rangeEnd: 'cover 50%',
  } as ScrollAnimation));
}
function paint() {
  if (native && !still.matches) return;
  for (const [el, at] of parts) Object.assign(el.style, at(p));
}

function layout() {
  vh = pin.clientHeight;
  const vw = root.clientWidth;
  const bar = keys.clientHeight;
  const top = phone.matches ? 76 : 80;
  if (phone.matches) {
    const scale = (vw - 32) / 430;
    app = { width: 430, height: Math.round(Math.min(760, (vh - top - bar) / scale)), scale, top };
  } else {
    const scale = Math.min((vw - 48) / 1280, (vh - top - bar) / 800, 1.2);
    app = { width: 1280, height: 800, scale, top: Math.max(top, top + (vh - top - bar - 800 * scale) / 2) };
  }
  demo.style.setProperty('--ww', `${app.width * app.scale}px`);
  demo.style.setProperty('--wh', `${app.height * app.scale}px`);
  rest = Math.max(vh * 0.61, Math.min(hero.offsetTop + hero.offsetHeight + 40, vh * 0.8));
  fit();
  rig();
  measure();
}

// Positions are read once, when something changes size, and never while scrolling.
let travel = 1;
let line = { top: 0, height: 1 };
function measure() {
  const top = (el: Element) => el.getBoundingClientRect().top + scrollY;
  travel = stage.offsetHeight - vh;
  const all: Mark[] = [
    [0, 'dawn', false], [travel * 0.27, 'night', false], [travel + vh - 90, 'night', true],
    ...$$('.sunrise, .sunset, section[data-tone]').map((el): Mark => {
      const tone = el.dataset.tone;
      if (tone) return [top(el) - 40, tone, !el.classList.contains('close')];
      return [top(el) - 40, el.classList.contains('sunset') ? 'mist' : 'night', false];
    }),
    ...$$('.sunrise, .sunset').map((el): Mark => [top(el) + el.offsetHeight * 0.5, el.classList.contains('sunset') ? 'night' : 'mist', false]),
  ];
  marks = all.sort((a, b) => a[0] - b[0]);
  line = { top: top(say), height: say.offsetHeight };
  wake();
}

function tick() {
  frame = 0;
  const y = scrollY;
  p = clamp(y / travel);
  if (still.matches) p = Number(p > 0.45);
  paint();
  hero.inert = p > 0.19;
  keys.classList.toggle('on', p > 0.5);
  demo.classList.toggle('live', ready && p > 0.46);
  if (p < 0.46) release();
  let mark = marks[0]!;
  for (const next of marks) if (next[0] <= y) mark = next;
  if (nav.dataset.tone !== mark[1]) nav.dataset.tone = mark[1];
  nav.classList.toggle('over', mark[2]);
  words(y);
}
const wake = () => { frame ||= requestAnimationFrame(tick); };
addEventListener('wheel', () => release(), { passive: true });
addEventListener('scroll', wake, { passive: true });
addEventListener('resize', layout);
still.addEventListener('change', layout);

// ---- Bolty, running in the window ----
let iframe: HTMLIFrameElement | null = null;
let ready = false;

function fit() {
  if (!iframe) return;
  iframe.style.width = `${app.width}px`;
  iframe.style.height = `${app.height}px`;
  iframe.style.transform = `scale(${app.scale})`;
}
function load() {
  if (iframe) return;
  iframe = document.createElement('iframe');
  iframe.title = 'Bolty demo inbox';
  iframe.tabIndex = -1;
  iframe.src = '/demo/index.html?theme=dark';
  fit();
  demo.insertBefore(iframe, $('.enter', demo));
}
const tell = (message: object) => iframe?.contentWindow?.postMessage(message, location.origin);
const release = () => {
  if (!demo.classList.contains('engaged')) return;
  demo.classList.remove('engaged');
  if (iframe && document.activeElement === iframe) iframe.blur();
};
const engage = () => {
  if (!iframe || !ready || phone.matches) return;
  demo.classList.add('engaged');
  iframe.focus({ preventScroll: true });
};
$('.enter').addEventListener('click', engage);
// Leaving the window hands the wheel back to the page.
demo.addEventListener('pointerleave', () => demo.classList.contains('engaged') && setTimeout(() => !demo.matches(':hover') && release(), 500));

const buttons = new Map($$('[data-key]').map((button) => [button.dataset.key!, button]));
const timers = new Map<string, number>();
const flash = (name: string) => {
  const button = buttons.get(name);
  if (!button) return;
  button.classList.add('hit');
  clearTimeout(timers.get(name));
  timers.set(name, window.setTimeout(() => button.classList.remove('hit'), 160));
};
// Search and commands take typing, so the keyboard goes in with them. It has to arrive
// first: focusing the frame afterwards would take the caret out of their text field.
const typed = new Set(['/', 'meta+k']);
const press = (name: string) => {
  const meta = name.startsWith('meta+');
  if (typed.has(name)) engage();
  tell({ bolty: 'key', key: { key: meta ? name.slice(5) : name, metaKey: meta } });
  flash(name);
};
for (const [name, button] of buttons) button.addEventListener('click', () => press(name));

addEventListener('message', (event) => {
  if (!iframe || event.source !== iframe.contentWindow) return;
  if (event.data?.bolty === 'ready') { ready = true; wake(); }
  if (event.data?.bolty !== 'pressed') return;
  flash(event.data.meta ? `meta+${event.data.key}` : event.data.key);
  // Escape also hands the wheel back. Keys keep working from out here.
  if (event.data.key === 'Escape') release();
});
// With the window on screen, the keyboard belongs to it.
addEventListener('keydown', (event) => {
  if (!ready || p < 0.5 || scrollY > travel + vh * 0.2 || event.altKey) return;
  const at = document.activeElement;
  if (at && at !== document.body && !keys.contains(at)) return;
  const name = event.metaKey || event.ctrlKey ? `meta+${event.key}` : event.key;
  if (!buttons.has(name) || (event.key === 'Enter' && at !== document.body)) return;
  event.preventDefault();
  press(name);
});

// ---- the statement lights up as it is read ----
const say = $('[data-words]');
for (const node of [say.firstChild as Text, say.lastElementChild!.firstChild as Text]) {
  const pieces = node.data.split(/(\s+)/).filter(Boolean).map((part) => {
    if (/^\s+$/.test(part)) return part;
    const word = document.createElement('span');
    word.className = 'w';
    word.textContent = part;
    return word;
  });
  node.replaceWith(...pieces);
}
const spoken = $$('.w', say);
let read = -1;
function words(y: number) {
  const next = still.matches ? spoken.length : Math.ceil(clamp((y + vh * 0.86 - line.top) / (line.height + vh * 0.32)) * spoken.length);
  if (next === read) return;
  read = next;
  spoken.forEach((word, i) => word.classList.toggle('dim', i >= read));
}

// ---- Wi-Fi ----
const wifi = $('.switch');
wifi.addEventListener('click', () => {
  const on = wifi.getAttribute('aria-checked') !== 'true';
  wifi.setAttribute('aria-checked', String(on));
  $('.offline').classList.toggle('off', !on);
  $('[data-on]').hidden = !on;
  $('[data-off]').hidden = on;
});

// ---- the relay ----
const route = $('.route');
const trace = () => {
  const [up, down] = [$('.up', route), $('.down', route)];
  const { width: w, height: h } = up.getBoundingClientRect();
  const { width: x, height: y } = down.getBoundingClientRect();
  if (!w) return;
  $('i', up).style.offsetPath = `path("M0 0 V${h - 26} Q0 ${h - 1} 26 ${h - 1} H${w}")`;
  $('i', down).style.offsetPath = `path("M0 ${y - 1} H${x - 26} Q${x - 1} ${y - 1} ${x - 1} ${y - 26} V0")`;
};
trace();
addEventListener('resize', trace);
new IntersectionObserver(([entry]) => route.classList.toggle('go', entry!.isIntersecting), { threshold: 0.3 }).observe(route);

// ---- lights off ----
const end = $('.close');
const lamp = $('.lamp');
const light = (on: boolean) => { end.classList.toggle('dark', !on); lamp.setAttribute('aria-pressed', String(on)); };
lamp.addEventListener('click', () => light(end.classList.contains('dark')));
let bedtime: number | undefined;
new IntersectionObserver(([entry]) => {
  clearTimeout(bedtime);
  if (entry!.isIntersecting) bedtime = window.setTimeout(() => light(false), 900);
  else light(true);
}, { threshold: 0.75 }).observe(end);

layout();
document.fonts.ready.then(layout);
new ResizeObserver(measure).observe($('main'));
// The app starts in a quiet moment, so it never competes with the first scroll.
const idle = window.requestIdleCallback ?? ((run: () => void) => setTimeout(run, 300));
addEventListener('load', () => idle(function start() {
  if (lenis?.isScrolling) setTimeout(start, 200);
  else load();
}));
