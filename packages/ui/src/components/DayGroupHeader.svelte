<!-- Day-group section header: label and count, intentionally without divider rules. -->
<script lang="ts">
	interface Props {
		label: string;
		count: number;
	}

	let { label, count }: Props = $props();
</script>

<div
	class="flex items-center gap-4 px-[clamp(32px,7vw,120px)] pt-7 pb-2 text-[10px] font-semibold uppercase tracking-[1.1px] text-ink-4"
>
	<span>{label}</span>
	<span class="flex-1"></span>
	<span class="font-normal tabular-nums">{count}</span>
</div>
