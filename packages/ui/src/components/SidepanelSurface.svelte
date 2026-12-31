<!-- Sidepanel companion: compact quick-glance surface; full triage lives in the app tab (Phase 8) -->
<script lang="ts">
	import { formatShortDate, getWorkspaceContext, loadThread, threadKey } from "../workspace";

	import { getUiPlatform } from "../platform";

	import Icon from "./Icon.svelte";

	const ws = getWorkspaceContext();

	const statusColor = $derived(
		ws.offline || ws.bannerTone === "error" ? "var(--warn)" : "var(--accent)"
	);

	function openWorkspace() {
		void getUiPlatform().openAppTab();
	}
</script>

<div class="app-root flex h-screen flex-col bg-bg font-sans">
	<header class="flex items-center gap-2 border-b border-line bg-panel px-3 py-2.5">
		<span
			class="grid size-6 shrink-0 place-items-center rounded-[7px] text-white"
			style="background: linear-gradient(150deg, var(--accent), oklch(0.48 0.16 285));"
		>
			<Icon name="bolt" size={13} />
		</span>
		<span class="min-w-0 flex-1 truncate text-[13px] font-medium text-ink">
			{ws.activeAccount?.email ?? "Bolty"}
		</span>
		<button
			type="button"
			class="shrink-0 rounded-full border border-line px-2.5 py-1 text-[11px] font-medium text-ink-2 transition-colors hover:bg-bg-2"
			onclick={openWorkspace}
		>
			Open workspace
		</button>
	</header>

	<div class="flex items-center gap-2 border-b border-line px-3 py-2 text-xs text-ink-3">
		<span class="size-1.5 shrink-0 rounded-full" style="background: {statusColor};"></span>
		<span class="min-w-0 truncate">
			{ws.offline ? "Offline — reading stays local, actions are queued." : ws.syncMessage}
		</span>
	</div>

	<div class="grid grid-cols-2 gap-2 px-3 py-2.5">
		<div class="rounded-[10px] border border-line bg-panel px-3 py-2">
			<p class="text-[10px] font-semibold uppercase tracking-[0.08em] text-ink-4">Pending queue</p>
			<p class="mt-0.5 text-lg font-bold text-ink">{ws.syncSummary?.pendingOperations ?? 0}</p>
		</div>
		<div class="rounded-[10px] border border-line bg-panel px-3 py-2">
			<p class="text-[10px] font-semibold uppercase tracking-[0.08em] text-ink-4">Mailbox</p>
			<p class="mt-0.5 truncate text-lg font-bold text-ink">{ws.activeMailbox?.name ?? "Inbox"}</p>
		</div>
	</div>

	<div class="min-h-0 flex-1 overflow-y-auto px-3 pb-3">
		{#if ws.threads.length === 0}
			<div
				class="rounded-[10px] border border-dashed border-line px-3 py-4 text-center text-[13px] text-ink-3"
			>
				No mail cached yet. Bolty keeps syncing in the background once Gmail is connected.
			</div>
		{/if}

		<div class="grid gap-1.5">
			{#each ws.threads.filter((t) => !t.draft_id).slice(0, 8) as thread (threadKey(thread))}
				<button
					type="button"
					class="rounded-[10px] border px-3 py-2 text-left transition-colors hover:bg-bg-2 {threadKey(thread) ===
					ws.selectedThreadKey
						? 'border-accent-soft bg-accent-soft/40'
						: 'border-line bg-panel'}"
					onclick={() => void loadThread(ws, threadKey(thread))}
				>
					<div class="flex items-center justify-between gap-2">
						<span class="min-w-0 truncate text-[13px] font-medium text-ink">{thread.subject}</span>
						<span class="shrink-0 text-[11px] text-ink-4">{formatShortDate(thread.last_message_at)}</span>
					</div>
					<p class="mt-0.5 line-clamp-2 text-xs leading-relaxed text-ink-3">{thread.snippet}</p>
				</button>
			{/each}
		</div>

		{#if ws.threadDetail}
			<div class="mt-2 rounded-[10px] border border-line bg-panel px-3 py-2.5">
				<p class="text-[13px] font-medium text-ink">{ws.threadDetail.thread.subject}</p>
				<p class="mt-0.5 truncate text-[11px] text-ink-4">
					{ws.threadDetail.thread.participants.join(", ")}
				</p>
				<p class="mt-1.5 text-xs leading-relaxed text-ink-3">
					{ws.threadDetail.messages.at(-1)?.snippet ?? "Open the full workspace to read this thread."}
				</p>
			</div>
		{/if}
	</div>
</div>
