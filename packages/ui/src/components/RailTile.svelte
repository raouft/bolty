<!-- A 32pt tile in the account rail (macOS: RailTile in AccountRail.swift). Avatar tiles take Slack's ring: 2pt, 3pt out, ink when active, ink-4 on hover. -->
<script lang="ts">
	import type { Snippet } from "svelte";

	import { tooltip } from "../tooltip.svelte";

	interface Props {
		active: boolean;
		/** Tooltip: "Label" or "Label  Key". */
		hint: string;
		label: string;
		badge?: string | null;
		/** Signed out: a warning triangle takes the badge's corner. */
		warning?: boolean;
		/** Avatar tile: no background, a ring for hover/active. Icon tiles keep the filled hover. */
		avatar?: boolean;
		/** Being dragged: just the avatar, no ring. */
		lifted?: boolean;
		/** Shown while ⌘ is held, e.g. "⌘2". */
		shortcut?: string | null;
		onclick: (event: MouseEvent) => void;
		oncontextmenu?: (event: MouseEvent) => void;
		children: Snippet;
	}

	let { active, hint, label, badge = null, warning = false, avatar = false, lifted = false, shortcut = null, onclick, oncontextmenu, children }: Props = $props();
</script>

<button
	type="button"
	{onclick}
	{oncontextmenu}
	use:tooltip={{ text: hint, side: "right" }}
	aria-label={label}
	aria-pressed={active}
	class={[
		"relative grid size-8 shrink-0 place-items-center rounded-[8px] outline-none focus-visible:ring-2 focus-visible:ring-accent",
		avatar
			? !lifted &&
				(active
					? "shadow-[0_0_0_3px_var(--color-bg),0_0_0_5px_var(--color-ink)]"
					: "hover:shadow-[0_0_0_3px_var(--color-bg),0_0_0_5px_var(--color-ink-4)]")
			: active
				? "bg-bg-3 text-ink"
				: "text-ink-3 hover:bg-bg-2",
	]}
>
	{@render children()}
	{#if warning}
		<!-- The bg-coloured stroke cuts the triangle out of the avatar, like Slack's status dot; the caution stroke rounds its corners. -->
		<!-- The viewBox pads the 16-unit glyph by 3 so the cut-out isn't clipped. -->
		<svg viewBox="-3 -3 22 22" class="absolute -right-[9px] -top-[9px] size-[22px]" aria-hidden="true">
			<path d="M8 4.4 12.9 12.4H3.1Z" fill="var(--caution)" stroke="var(--color-bg)" stroke-width="8.5" stroke-linejoin="round" />
			<path d="M8 4.4 12.9 12.4H3.1Z" fill="var(--caution)" stroke="var(--caution)" stroke-width="3.5" stroke-linejoin="round" />
			<rect x="7.1" y="5.6" width="1.8" height="4.6" rx="0.9" fill="oklch(0.25 0.03 80)" />
			<circle cx="8" cy="12" r="1" fill="oklch(0.25 0.03 80)" />
		</svg>
	{:else if badge}
		<span
			class="absolute -right-1 -top-1 grid h-3.5 min-w-3.5 place-items-center rounded-full bg-accent px-[3px] ring-[2.5px] ring-bg text-[9px] font-bold leading-none tabular-nums text-white"
		>
			{badge}
		</span>
	{/if}
	{#if shortcut}
		<span
			class="pointer-events-none absolute -bottom-1.5 -right-1.5 rounded-[4px] border border-line-2 bg-panel px-[3px] py-px text-[9px] font-semibold leading-none tabular-nums text-ink-2 shadow-[0_2px_6px_oklch(0_0_0/0.25)]"
			style:animation="tooltip-in 100ms ease-out"
		>
			{shortcut}
		</span>
	{/if}
</button>
