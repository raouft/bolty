<!-- Offline pill; healthy sync stays silent, errors go to SyncNoticeBar -->
<script lang="ts">
	import { getWorkspaceContext } from "../workspace";

	const ws = getWorkspaceContext();

	const status = $derived.by(() => {
		if (ws.offline) {
			return { color: "var(--warn)", label: "Offline", pulse: false };
		}
		return null;
	});
</script>

{#if status}
	<div
		class="inline-flex max-w-[280px] items-center gap-1.5 rounded-full border border-line bg-panel px-2.5 py-1 font-mono text-[11px] text-ink-3"
		role="status"
		aria-live="polite"
	>
		<span
			class={["size-1.5 shrink-0 rounded-full", status.pulse && "animate-pulse"]}
			style="background: {status.color};"
		></span>
		<span class="truncate">{status.label}</span>
	</div>
{/if}
