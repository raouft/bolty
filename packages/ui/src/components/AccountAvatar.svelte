<!-- Account photo from the Google profile, falling back to the label's initial -->
<script lang="ts">
	let {
		label,
		avatarUrl,
		square = false,
		class: className = "",
	}: { label: string; avatarUrl: string | null | undefined; square?: boolean; class?: string } = $props();

	let failedUrl = $state<string | null>(null);
	const initial = $derived(label.trim().charAt(0).toUpperCase() || "?");
</script>

<span class={["grid shrink-0 place-items-center overflow-hidden bg-accent font-semibold text-white", square ? "rounded-[8px]" : "rounded-full", className]}>
	{#if avatarUrl && failedUrl !== avatarUrl}
		<img
			src={avatarUrl}
			alt=""
			referrerpolicy="no-referrer"
			class="size-full object-cover"
			onerror={() => (failedUrl = avatarUrl)}
		/>
	{:else}
		{initial}
	{/if}
</span>
