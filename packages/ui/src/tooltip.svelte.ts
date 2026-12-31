// Quick tooltips for icon buttons (TooltipHost.svelte draws them; macOS: Tooltip.swift). Native `title` is slow.
import type { Action } from 'svelte/action';

/** `right` for controls in a vertical strip (the account rail), where below would cover the next control. */
export type TooltipSide = 'below' | 'right';

export interface TooltipShown {
  label: string;
  key: string | null;
  side: TooltipSide;
  rect: DOMRect;
  owner: HTMLElement;
}

export const tooltipState = $state<{ current: TooltipShown | null }>({ current: null });

const DELAY_MS = 350;
// Moving straight to another control shows its tooltip at once.
const WARM_MS = 300;
let hiddenAt = 0;

export function hideTooltip() {
  if (tooltipState.current) hiddenAt = Date.now();
  tooltipState.current = null;
}

type TooltipParam = string | null | undefined | { text: string; side: TooltipSide };

/** `text` is "Label" or "Label  Key"; two spaces set off the shortcut. */
export const tooltip: Action<HTMLElement, TooltipParam> = (node, initial) => {
  let param = initial;
  const textOf = () => (typeof param === 'object' && param ? param.text : param);
  let timer: ReturnType<typeof setTimeout> | undefined;

  const show = () => {
    const text = textOf();
    if (!text || !node.isConnected) return;
    const [label, key] = text.split('  ');
    const side = typeof param === 'object' && param ? param.side : 'below';
    tooltipState.current = { label: label!, key: key ?? null, side, rect: node.getBoundingClientRect(), owner: node };
  };
  const enter = () => {
    clearTimeout(timer);
    timer = setTimeout(show, Date.now() - hiddenAt < WARM_MS ? 0 : DELAY_MS);
  };
  const leave = () => {
    clearTimeout(timer);
    if (tooltipState.current?.owner === node) hideTooltip();
  };
  const press = () => {
    clearTimeout(timer);
    if (tooltipState.current?.owner === node) tooltipState.current = null;
  };

  node.addEventListener('mouseenter', enter);
  node.addEventListener('mouseleave', leave);
  node.addEventListener('pointerdown', press);
  return {
    update(next) {
      param = next;
      if (tooltipState.current?.owner === node) (textOf() ? show : leave)();
    },
    destroy() {
      leave();
      node.removeEventListener('mouseenter', enter);
      node.removeEventListener('mouseleave', leave);
      node.removeEventListener('pointerdown', press);
    },
  };
};
