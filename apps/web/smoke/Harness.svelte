<!-- The composer, a thread, an email's body or the command palette, over a fake core, with the app's real shortcuts. -->
<script lang="ts">
	import CommandPalette from "../../../packages/ui/src/components/CommandPalette.svelte";
	import ComposerCard from "../../../packages/ui/src/components/ComposerCard.svelte";
	import ComposerPane from "../../../packages/ui/src/components/ComposerPane.svelte";
	import FocusView from "../../../packages/ui/src/components/FocusView.svelte";
	import LinkStatus from "../../../packages/ui/src/components/LinkStatus.svelte";
	import TooltipHost from "../../../packages/ui/src/components/TooltipHost.svelte";
	import EmailBodyFrame from "../../../packages/ui/src/components/email-body-frame.svelte";
	import { setWorkspaceContext, type WorkspaceState } from "../../../packages/ui/src/workspace";

	let { ws, inline, reader, email, palette, ran }: { ws: WorkspaceState; inline: boolean; reader: boolean; email: string | null; palette: boolean; ran: string[] } = $props();
	let hoveredLink = $state("");
	// svelte-ignore state_referenced_locally
	setWorkspaceContext(ws);

	const actions = [
		...["Reply", "Archive", "Copy message"].map((label) => ({ id: label, label, group: "On “Lunch”", shortcut: ["⌘", label[0]] })),
		...Array.from({ length: 20 }, (_, i) => ({ id: `go-${i}`, label: `Go to ${i}`, group: "Go to", detail: "Somewhere" })),
	];
</script>

{#if palette}
	{#if ws.commandMenuOpen}
		<CommandPalette {actions} onrun={(action) => ran.push(action.id)} onclose={() => (ws.commandMenuOpen = false)} />
	{/if}
{:else if reader}
	<div class="flex h-screen flex-col"><FocusView /></div>
	<TooltipHost />
{:else if email !== null}
	<EmailBodyFrame html={email} onhoverlink={(url) => (hoveredLink = url)} />
	<LinkStatus url={hoveredLink} />
{:else if inline}
	<div class="overflow-y-auto p-8"><ComposerCard inline /></div>
{:else}
	<ComposerPane />
{/if}
