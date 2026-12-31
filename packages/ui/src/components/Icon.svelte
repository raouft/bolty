<!-- Hugeicons stroke icon by Bolty name (macOS: Icon in Theme.swift) -->
<script lang="ts">
	import { icons, svgAttributes, type IconName } from "../icons";

	interface Props {
		name: IconName;
		size?: number;
		class?: string;
	}

	let { name, size = 16, class: className = "" }: Props = $props();
</script>

<svg
	viewBox="0 0 24 24"
	style="width: {size}px; height: {size}px; flex-shrink: 0;"
	class={className}
	fill="none"
	aria-hidden="true"
>
	{#each icons[name] as [tag, attributes], i (i)}
		<svelte:element this={tag} {...svgAttributes(attributes)} />
	{/each}
</svg>
