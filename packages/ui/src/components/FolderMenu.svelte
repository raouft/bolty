<!-- Folder dropdown items; ViewTabs wraps them in Dropdown -->
<script lang="ts">
	import type { IconName } from "../icons";
	import type { ViewId } from "../workspace";

	import Icon from "./Icon.svelte";

	export interface FolderEntry {
		id: ViewId;
		label: string;
		icon: IconName;
		count: number;
	}

	interface Props {
		folders: FolderEntry[];
		activeId: ViewId;
		onselect: (id: ViewId) => void;
	}

	let { folders, activeId, onselect }: Props = $props();
</script>

{#each folders as folder (folder.id)}
	{@const active = folder.id === activeId}
	<button
		type="button"
		class={[
			"flex w-full items-center gap-2.5 rounded-[7px] px-2.5 py-2 text-left text-[13px]",
			active
				? "bg-bg-3 font-semibold text-ink"
				: "font-[450] text-ink-2 hover:bg-bg-3",
		]}
		onclick={() => onselect(folder.id)}
	>
		<Icon
			name={folder.icon}
			size={15}
			class={active ? "text-ink" : "text-ink-3"}
		/>
		<span class="flex-1 text-left">{folder.label}</span>
		{#if folder.count > 0}
			<span class="text-[11px] tabular-nums text-ink-3">{folder.count}</span>
		{/if}
		{#if active}
			<Icon name="check" size={13} class="text-ink-3" />
		{/if}
	</button>
{/each}
