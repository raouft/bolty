<!-- The full-bleed photo behind loading, sign-in and the web app's gate screens; content sits low and centred in white -->
<script lang="ts">
	import type { Snippet } from "svelte";

	let { class: className = "fixed inset-0", children }: { class?: string; children: Snippet } = $props();

	const background = new URL("../assets/loading-bg.webp", import.meta.url).href;
	const boltySymbol = new URL("../assets/bolty-symbol.svg", import.meta.url).href;

	let imageLoaded = $state(false);
</script>

<div class={[className, "overflow-hidden bg-bg font-sans text-white"]}>
	<img
		src={background}
		alt=""
		onload={() => (imageLoaded = true)}
		class={[
			"absolute inset-0 size-full scale-105 object-cover transition-[opacity,transform] duration-[1200ms] ease-out motion-reduce:transition-none",
			imageLoaded ? "scale-100 opacity-100" : "opacity-0",
		]}
	/>
	<div class="absolute inset-0 bg-gradient-to-b from-black/30 via-black/10 to-black/60"></div>
	<div class="absolute inset-x-0 bottom-[18vh] flex flex-col items-center px-6 text-center">
		<img src={boltySymbol} alt="Bolty" class="h-6 w-auto opacity-90" />
		{@render children()}
	</div>
</div>
