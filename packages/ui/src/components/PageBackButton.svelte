<!-- The chevron in a page's top-left corner, shared by the reader and Settings (macOS: PageHeader.swift) -->
<script lang="ts">
	import { tooltip } from "../tooltip.svelte";
	import Icon from "./Icon.svelte";

	interface Props {
		onclick: () => void;
		label: string;
		hint: string;
		element?: HTMLButtonElement;
	}

	let { onclick, label, hint, element = $bindable() }: Props = $props();
</script>

<button
	bind:this={element}
	type="button"
	{onclick}
	use:tooltip={hint}
	aria-label={label}
	class="absolute left-10 top-[12px] z-10 grid size-7 place-items-center text-ink-4 hover:text-ink"
>
	<Icon name="chevron" size={15} class="rotate-180" />
</button>
