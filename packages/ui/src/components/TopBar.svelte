<!-- Top bar: folder menu · sync status, compose, search. The account rail owns brand, accounts and Settings. -->
<script lang="ts">
	import { compose, getWorkspaceContext } from "../workspace";
	import { tooltip } from "../tooltip.svelte";

	import Icon from "./Icon.svelte";
	import SyncPill from "./SyncPill.svelte";
	import ViewTabs from "./ViewTabs.svelte";

	const ws = getWorkspaceContext();

	function openSearch() {
		ws.openMenu = null;
		ws.searchOpen = true;
		ws.searchFocus += 1;
	}
</script>

<header class="topbar flex h-[52px] shrink-0 items-center gap-6 border-b border-line bg-bg pl-6 pr-10 font-sans">
	<div class="flex min-w-0 flex-1 items-center">
		<ViewTabs />
	</div>

	<div class="ml-auto flex shrink-0 items-center justify-end gap-3">
		<SyncPill />
		<button
			type="button"
			onclick={() => {
				ws.openMenu = null;
				void compose(ws, "New");
			}}
			use:tooltip={"New message  C"}
			aria-label="New message"
			class="grid size-8 place-items-center rounded-[8px] border border-line text-ink-3 hover:bg-bg-3 hover:text-ink active:scale-[0.97]"
		>
			<Icon name="compose" size={16} />
		</button>
		<button
			type="button"
			onclick={openSearch}
			use:tooltip={"Search  /"}
			aria-label="Search"
			class="grid size-8 place-items-center rounded-[8px] border border-line text-ink-3 hover:bg-bg-3 hover:text-ink active:scale-[0.97]"
		>
			<Icon name="search" size={16} />
		</button>
	</div>
</header>
