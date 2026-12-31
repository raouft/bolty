<!-- Top-level layout frame: account rail + topbar + nested rounded panel stage — ported from fd-app.jsx App shell -->
<script lang="ts">
	import type { Snippet } from "svelte";

	import { getWorkspaceContext } from "../workspace";

	import AccountRail from "./AccountRail.svelte";
	import SearchView from "./SearchView.svelte";
	import SyncNoticeBar from "./SyncNoticeBar.svelte";
	import TopBar from "./TopBar.svelte";

	interface Props {
		/** Panel interior: list surface / focus surface / hints / focus bar. */
		children: Snippet;
		/** Floating layer outside the panel: palette, help, dialogs. */
		overlays?: Snippet;
		/** Bottom stack above the sync notice: undo-send, toast, bulk bar (Shell.swift overlays). */
		bottom?: Snippet;
	}

	let { children, overlays, bottom }: Props = $props();

	const ws = getWorkspaceContext();
</script>

<div
	class="app-root relative flex h-screen overflow-hidden bg-bg text-ink"
>
	{#if ws.showsRail}
		<AccountRail />
	{/if}

	<div class="flex min-w-0 flex-1 flex-col">
		{#if ws.showsTopBar}
			{#if ws.searchOpen}
				<SearchView />
			{:else}
				<TopBar />
			{/if}
		{/if}

		<div class="flex min-h-0 flex-1">
			<div
				class="relative flex flex-1 flex-col overflow-hidden bg-panel"
			>
				{@render children()}
			</div>
		</div>
	</div>

	{@render overlays?.()}
	<div class="pointer-events-none fixed inset-x-0 bottom-0 z-[90] flex flex-col items-center gap-4 px-5 pb-5 *:pointer-events-auto">
		{@render bottom?.()}
		<SyncNoticeBar />
	</div>
</div>
