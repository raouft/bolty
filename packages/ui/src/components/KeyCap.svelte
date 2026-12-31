<!-- Keycap that swaps modifier glyphs for icons (mockup fd-shared.jsx KeyCap) -->
<script lang="ts">
	import type { IconName } from "../icons";

	import Icon from "./Icon.svelte";

	const KEY_GLYPHS: Record<string, IconName> = {
		"⇧": "shift",
		"⌘": "command",
		"⏎": "enter",
		"⇥": "tab",
		"⌥": "option",
		"→": "arrowright",
	};

	interface Props {
		char: string;
		size?: number;
		/** Visual variant: default light key or focus-bar key */
		variant?: "key" | "fb";
	}

	let { char, size = 11, variant = "key" }: Props = $props();

	const icon = $derived(KEY_GLYPHS[char]);
</script>

<span
	class={[
		"inline-flex items-center justify-center rounded font-mono font-semibold",
		variant === "key" &&
			"h-[18px] min-w-[18px] border border-line-2 bg-panel px-[5px] text-[10px] text-ink-3",
		variant === "fb" &&
			"h-[17px] min-w-[17px] rounded-[4px] border border-line-2 bg-bg-2 px-1 text-[10px] text-ink-3",
	]}
>
	{#if icon}
		<Icon name={icon} {size} />
	{:else}
		{char}
	{/if}
</span>
