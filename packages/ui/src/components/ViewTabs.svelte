<!-- Primary view tabs + folder dropdown trigger — ported from fd-app.jsx tabs nav -->
<script lang="ts">
	import { UI_SPEC, viewIcon, viewSpec } from "../ui-spec";
	import { getWorkspaceContext, selectView, showingView, type ViewId } from "../workspace";

	import Dropdown from "./Dropdown.svelte";
	import FolderMenu, { type FolderEntry } from "./FolderMenu.svelte";
	import Icon from "./Icon.svelte";

	const ws = getWorkspaceContext();
	function countFor(view: ViewId): number {
		return ws.mailboxes.find((m) => m.id === viewSpec(view).mailbox)?.total_count ?? 0;
	}

	const folders = $derived<FolderEntry[]>(
		UI_SPEC.folders.map((id) => ({ id, icon: viewIcon(id), label: viewSpec(id).label, count: countFor(id) })),
	);
	const activeFolder = $derived(folders.find((f) => f.id === ws.activeViewId) ?? null);
	const shownFolder = $derived(activeFolder ?? folders[0]!);

	function go(id: ViewId) {
		ws.openMenu = null;
		if (!showingView(ws, id)) void selectView(ws, id);
	}

</script>

<nav class="flex min-w-0 items-center gap-5 overflow-visible">
	<div class="relative shrink-0">
		<button
			type="button"
			aria-haspopup="menu"
			aria-expanded={ws.openMenu === "folder"}
			class={[
				"flex h-8 items-center gap-2 rounded-[8px] px-2.5 text-[14px] font-[450] outline-none active:scale-[0.97]",
				activeFolder ? "bg-bg-3 text-ink" : "text-ink-4",
			]}
			onclick={() => (ws.openMenu = ws.openMenu === "folder" ? null : "folder")}
		>
			<Icon name={shownFolder.icon} size={15} class={activeFolder ? "text-ink-2" : ""} />
			{shownFolder.label}
			{#if shownFolder.count > 0}
				<span class="text-[11px] font-medium tabular-nums text-ink-4">{shownFolder.count}</span>
			{/if}
			<Icon name="updown" size={14} class="text-ink-4" />
		</button>

		<Dropdown id="folder" align="left" width={220}>
			<FolderMenu {folders} activeId={ws.activeViewId} onselect={go} />
		</Dropdown>
	</div>
</nav>
