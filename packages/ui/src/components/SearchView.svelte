<!-- Search replaces the top bar while open: suggestions cover the list while editing, and after Enter
     the results list shows under the same input (macOS: SearchView.swift) -->
<script lang="ts">
	import { untrack } from "svelte";

	import { core, type Contact } from "../core";
	import { tooltip } from "../tooltip.svelte";
	import { getWorkspaceContext, runSearch, selectView } from "../workspace";

	import Icon from "./Icon.svelte";

	const ws = getWorkspaceContext();

	let query = $state(ws.search);
	let contacts = $state<Contact[]>([]);
	let recents = $state<string[]>([]);
	// -1: Enter searches the typed text.
	let idx = $state(-1);
	let inputEl = $state<HTMLInputElement>();

	// Results show once the typed query is the one that ran.
	const editing = $derived(!ws.search || query.trim() !== ws.search);
	const shownRecents = $derived(
		recents.filter((recent) => recent.toLowerCase().includes(query.trim().toLowerCase())).slice(0, 6),
	);
	const rows = $derived([
		...contacts.map((contact) => `from:${contact.email}`),
		...shownRecents,
	]);

	// Opening search, and / while it's open, put the cursor in the input; returning to results from a thread doesn't.
	let focused = ws.search ? ws.searchFocus : -1;
	$effect(() => {
		const request = ws.searchFocus;
		if (request === focused) return;
		focused = request;
		untrack(() => {
			inputEl?.focus();
			inputEl?.select();
		});
	});

	$effect(() => {
		void core.recentSearches().then((list) => (recents = list)).catch(() => {});
	});

	$effect(() => {
		const value = query.trim();
		idx = -1;
		if (!value || !editing) {
			contacts = [];
			return;
		}
		const timer = setTimeout(() => {
			void core
				.searchContacts(value, 4)
				.then((list) => {
					if (query.trim() === value) contacts = list;
				})
				.catch(() => {});
		}, 80);
		return () => clearTimeout(timer);
	});

	function close() {
		if (ws.search) void selectView(ws, "inbox");
		else ws.searchOpen = false;
	}

	async function search(value: string) {
		query = value;
		inputEl?.blur();
		await runSearch(ws, value);
		void core.recentSearches().then((list) => (recents = list)).catch(() => {});
	}

	function onkeydown(event: KeyboardEvent) {
		if (event.key === "Escape") {
			event.preventDefault();
			if (ws.openMenu) ws.openMenu = null;
			else close();
		} else if (event.key === "ArrowDown") {
			event.preventDefault();
			idx = Math.min(rows.length - 1, idx + 1);
		} else if (event.key === "ArrowUp") {
			event.preventDefault();
			idx = Math.max(-1, idx - 1);
		} else if (event.key === "Enter") {
			event.preventDefault();
			void search(rows[idx] ?? query);
		}
	}
</script>

<!-- Icon and text line up with the suggestion rows' clock and text below. -->
<header class="flex h-[52px] shrink-0 items-center gap-2.5 border-b border-line bg-bg pr-10 pl-[38px] font-sans text-ink">
	<Icon name="search" size={18} class="text-ink-4" />
	<input
		bind:this={inputEl}
		bind:value={query}
		{onkeydown}
		placeholder="Search"
		spellcheck="false"
		class="min-w-0 flex-1 bg-transparent text-[20px] outline-none placeholder:text-ink-4"
	/>
	<button
		type="button"
		onclick={close}
		use:tooltip={"Close  Esc"}
		aria-label="Close search"
		class="grid size-8 place-items-center rounded-[8px] text-ink-3 hover:bg-bg-3 hover:text-ink active:scale-[0.97]"
	>
		<Icon name="close" size={16} />
	</button>
</header>

{#if editing}
	<div class="fixed bottom-0 left-14 right-0 top-[52px] z-[60] overflow-y-auto bg-bg py-3 font-sans">
		{#if query.trim()}
			<button
				type="button"
				onmouseenter={() => (idx = -1)}
				onclick={() => void search(query)}
				class={["flex w-full items-center gap-3 px-10 py-2.5 text-left", idx === -1 && "bg-bg-2"]}
			>
				<Icon name="search" size={14} class="shrink-0 text-ink-4" />
				<span class="min-w-0 truncate text-[14px] text-ink-2">Search all mail for “{query.trim()}”</span>
			</button>
		{/if}

		{#each contacts as contact, i (contact.email)}
			<button
				type="button"
				onmouseenter={() => (idx = i)}
				onclick={() => void search(`from:${contact.email}`)}
				class={["flex w-full items-baseline gap-3 px-10 py-2.5 text-left", idx === i && "bg-bg-2"]}
			>
				<span class="shrink-0 text-[14px] font-medium text-ink">{contact.name}</span>
				<span class="min-w-0 truncate text-[13px] text-ink-4">{contact.email}</span>
			</button>
		{/each}

		{#if contacts.length > 0 && shownRecents.length > 0}
			<div class="mx-10 my-3 border-t border-line"></div>
		{/if}

		{#each shownRecents as recent, j (recent)}
			{@const i = contacts.length + j}
			<button
				type="button"
				onmouseenter={() => (idx = i)}
				onclick={() => void search(recent)}
				class={["flex w-full items-center gap-3 px-10 py-2.5 text-left", idx === i && "bg-bg-2"]}
			>
				<Icon name="clock" size={14} class="shrink-0 text-ink-4" />
				<span class="min-w-0 truncate text-[14px] text-ink-2">{recent}</span>
			</button>
		{/each}
	</div>
{/if}
