<!-- Snippets list with inline editing for Settings. macOS: SnippetsSection in Features/Settings/SettingsView.swift -->
<script lang="ts">
	import type { Snippet } from "../core";
	import { removeSnippet, saveSnippet, getWorkspaceContext } from "../workspace";

	import SettingsRow from "./SettingsRow.svelte";

	const ws = getWorkspaceContext();

	// A snippet id, "new", or nothing open.
	let editing = $state<string | null>(null);
	let name = $state("");
	let body = $state("");

	const canSave = $derived(name.trim().length > 0 && body.trim().length > 0);

	function edit(snippet: Snippet | null) {
		editing = snippet?.id ?? "new";
		name = snippet?.name ?? "";
		body = snippet?.body ?? "";
	}

	async function save(existing: Snippet | null) {
		if (!canSave) return;
		await saveSnippet(ws, existing, name, body);
		editing = null;
	}

	async function remove(snippet: Snippet) {
		editing = null;
		await removeSnippet(ws, snippet.id);
	}
</script>

{#snippet editor(existing: Snippet | null)}
	<div class="grid gap-2 rounded-[10px] border border-line bg-bg-2 p-3">
		<!-- svelte-ignore a11y_autofocus -->
		<input
			type="text"
			aria-label="Snippet name"
			placeholder="Snippet name (e.g. Intro)"
			autofocus
			bind:value={name}
			class="w-full rounded-[6px] border border-line bg-panel px-2.5 py-2 text-[13px] text-ink outline-none placeholder:text-ink-4 focus:border-accent"
		/>
		<textarea
			rows={4}
			aria-label="Snippet body"
			placeholder={"Hi {{firstName}}, thanks for reaching out…"}
			bind:value={body}
			class="w-full resize-y rounded-[6px] border border-line bg-panel px-2.5 py-2 text-[13px] leading-relaxed text-ink outline-none placeholder:text-ink-4 focus:border-accent"
		></textarea>
		<p class="text-[12px] leading-relaxed text-ink-3">
			Variables: <span class="font-mono text-[11px]">{"{{firstName}}"}</span>,
			<span class="font-mono text-[11px]">{"{{fullName}}"}</span>,
			<span class="font-mono text-[11px]">{"{{email}}"}</span>,
			<span class="font-mono text-[11px]">{"{{subject}}"}</span>
		</p>
		<div class="flex items-center gap-2">
			{#if existing}
				<button type="button" onclick={() => void remove(existing)} class="rounded-[6px] px-2.5 py-1.5 text-[12.5px] font-medium text-warn hover:bg-bg-3">
					Delete
				</button>
			{/if}
			<span class="flex-1"></span>
			<button type="button" onclick={() => (editing = null)} class="rounded-[6px] px-2.5 py-1.5 text-[12.5px] font-medium text-ink-2 hover:bg-bg-3">
				Cancel
			</button>
			<button
				type="button"
				onclick={() => void save(existing)}
				disabled={!canSave}
				class="rounded-[6px] bg-accent px-3.5 py-1.5 text-[12.5px] font-medium text-white disabled:opacity-40"
			>
				Save
			</button>
		</div>
	</div>
{/snippet}

<SettingsRow label="Snippets" description="Reusable text. Insert one with the snippet button in a message">
	<button
		type="button"
		onclick={() => edit(null)}
		class="h-8 shrink-0 rounded-[8px] border border-line px-3 text-[13px] font-[450] text-ink-2 outline-none hover:bg-bg-3 hover:text-ink focus-visible:ring-2 focus-visible:ring-accent"
	>
		New snippet
	</button>
	{#snippet below()}
		<div class="mt-3 grid gap-1">
			{#if editing === "new"}
				{@render editor(null)}
			{/if}
			{#each ws.snippets as snippet (snippet.id)}
				{#if editing === snippet.id}
					{@render editor(snippet)}
				{:else}
					<button
						type="button"
						onclick={() => edit(snippet)}
						class="flex min-w-0 flex-col rounded-[8px] px-3 py-2 text-left outline-none hover:bg-bg-3 focus-visible:ring-2 focus-visible:ring-accent"
					>
						<span class="truncate text-[13.5px] font-medium text-ink">{snippet.name}</span>
						<span class="truncate text-[12.5px] text-ink-3">{snippet.body.replace(/\s+/g, " ")}</span>
					</button>
				{/if}
			{/each}
		</div>
	{/snippet}
</SettingsRow>
