<!-- Bolty mark: embossed on dark, flat on light (macOS: BoltySymbol in Theme.swift) -->
<script lang="ts">
	const embossed = new URL("../assets/bolty-symbol.svg", import.meta.url).href;
	const flat = new URL("../assets/bolty-symbol-flat.svg", import.meta.url).href;

	let { class: className = "", alt = "" }: { class?: string; alt?: string } = $props();
</script>

<img src={flat} {alt} class={["w-auto invert dark:hidden", className]} />
<img src={embossed} {alt} class={["hidden w-auto dark:block", className]} />
