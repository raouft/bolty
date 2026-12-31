<script lang="ts">
	import BoltySymbol from "./BoltySymbol.svelte";

	interface Props {
		title: string;
		body: string;
		action?: { label: string; run: () => void };
	}

	let { title, body, action }: Props = $props();
</script>

<div class="grid h-full flex-1 place-items-center p-10 pb-[14vh] font-sans">
	<div class="flex max-w-[320px] flex-col items-center text-center">
		<BoltySymbol class="h-5 opacity-25" />
		<h2 class="mt-5 text-[17px] font-semibold tracking-[-0.2px] text-ink">{title}</h2>
		<p class="mt-1.5 text-[13.5px] leading-[1.5] text-ink-3">{body}</p>
		{#if action}
			<button
				type="button"
				class="mt-5 rounded-full border border-line-2 px-3.5 py-1.5 text-[12.5px] font-medium text-ink-2 hover:bg-bg-2"
				onclick={action.run}
			>
				{action.label}
			</button>
		{/if}
	</div>
</div>
