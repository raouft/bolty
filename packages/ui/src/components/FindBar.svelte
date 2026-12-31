<!-- ⌘F in an open thread (macOS: FindBar.swift). Esc and ⌘F are in shortcuts.ts. -->
<script lang="ts">
	import { tooltip } from "../tooltip.svelte";
	import { getWorkspaceContext, type ThreadFind } from "../workspace";
	import Icon from "./Icon.svelte";

	let { find }: { find: ThreadFind } = $props();

	const ws = getWorkspaceContext();
	let input = $state<HTMLInputElement | null>(null);

	$effect(() => {
		void ws.findFocus;
		input?.focus();
		input?.select();
	});

	// The cursor goes back to the reply it came from.
	const returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : null;
	$effect(() => {
		return () => {
			if (returnTo?.isConnected && returnTo.isContentEditable) returnTo.focus();
		};
	});

	const status = $derived.by(() => {
		if (!find.query.trim()) return "";
		if (find.total > 0) return `${find.position + 1} of ${find.total}`;
		return find.settled ? "No results" : "";
	});

	function onWindowKeydown(event: KeyboardEvent) {
		if (!(event.metaKey || event.ctrlKey) || event.altKey || event.key.toLowerCase() !== "g") return;
		event.preventDefault();
		find.step(event.shiftKey ? -1 : 1);
	}

	function onInputKeydown(event: KeyboardEvent) {
		if (event.key !== "Enter" || event.isComposing) return;
		event.preventDefault();
		find.step(event.shiftKey ? -1 : 1);
	}
</script>

<svelte:window onkeydown={onWindowKeydown} />

<div
	data-find-bar
	role="search"
	class="absolute right-10 top-14 z-20 flex h-11 w-[340px] max-w-[calc(100%-5rem)] items-center gap-0.5 rounded-[10px] border border-line-2 bg-panel pl-3 pr-1.5 shadow-[0_8px_24px_-8px_rgb(0_0_0/0.3)]"
>
	<Icon name="search" size={15} class="shrink-0 text-ink-4" />
	<input
		bind:this={input}
		bind:value={find.query}
		onkeydown={onInputKeydown}
		type="text"
		placeholder="Find in conversation"
		aria-label="Find in conversation"
		autocomplete="off"
		spellcheck="false"
		class="ml-2 min-w-0 flex-1 bg-transparent text-[15px] text-ink outline-none placeholder:text-ink-4"
	/>
	<span class="shrink-0 px-2 text-[12.5px] tabular-nums text-ink-3" aria-live="polite">{status}</span>
	{#each [{ label: "Previous match", hint: "⇧⏎", turn: "-rotate-90", direction: -1 }, { label: "Next match", hint: "⏎", turn: "rotate-90", direction: 1 }] as const as button (button.direction)}
		<button
			type="button"
			disabled={find.total === 0}
			onclick={() => find.step(button.direction)}
			use:tooltip={`${button.label}  ${button.hint}`}
			aria-label={button.label}
			class="grid size-7 shrink-0 place-items-center rounded-[7px] text-ink-3 enabled:hover:bg-bg-3 enabled:hover:text-ink disabled:opacity-40"
		>
			<Icon name="chevron" size={14} class={button.turn} />
		</button>
	{/each}
	<button
		type="button"
		onclick={() => (ws.findOpen = false)}
		use:tooltip={"Close  Esc"}
		aria-label="Close find"
		class="grid size-7 shrink-0 place-items-center rounded-[7px] text-ink-3 hover:bg-bg-3 hover:text-ink"
	>
		<Icon name="close" size={14} />
	</button>
</div>
