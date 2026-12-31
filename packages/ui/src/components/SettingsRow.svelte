<!-- One settings row: label (+ muted description) left, control right; `below` puts a full-width block under the label. -->
<script lang="ts">
	import type { Snippet } from "svelte";

	interface Props {
		label: string;
		description?: string;
		children?: Snippet;
		below?: Snippet;
	}

	let { label, description, children, below }: Props = $props();
</script>

<div class="border-b border-line py-3.5">
	<div class="flex min-h-8 items-center gap-6">
		<div class="min-w-0 flex-1">
			<p class="text-[14px] font-[450] text-ink">{label}</p>
			{#if description}<p class="mt-0.5 text-[12.5px] leading-snug text-ink-3">{description}</p>{/if}
		</div>
		{@render children?.()}
	</div>
	{@render below?.()}
</div>
