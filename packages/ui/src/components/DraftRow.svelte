<!-- A draft as a row in the Drafts folder, styled like the inbox's: "Draft to …" · subject and text ·
     when (macOS: DraftRow in ListSurface.swift). Opens the draft. -->
<script lang="ts">
	import { core, type Draft } from "../core";
	import { formatListDate, getWorkspaceContext } from "../workspace";

	interface Props {
		draft: Draft;
		onopen: (draft: Draft) => void;
	}

	let { draft, onopen }: Props = $props();

	const ws = getWorkspaceContext();
	let to = $state("");

	$effect(() => {
		const first = [...draft.to, ...draft.cc, ...draft.bcc][0];
		if (!first) {
			to = "";
			return;
		}
		void core.recipientParts(first).then((parts) => {
			const mine = ws.accounts.some((account) => account.email.toLowerCase() === parts.email.toLowerCase());
			to = mine ? "Me" : parts.full_name || parts.email;
		});
	});

	// Queued to send: says so, with when it goes instead of when it was edited.
	const scheduled = $derived(draft.status === "scheduled" && draft.scheduled_at != null);
	// Held back by a failed attempt that will be retried, or given up on.
	const waiting = $derived(scheduled && !!draft.last_error);
	const failed = $derived(draft.status === "error");

	// The text up to a signature, on one line.
	const text = $derived(draft.body_text.split("\n--\n")[0]!.replace(/\s+/g, " ").trim());
</script>

<button
	type="button"
	class="group/row relative isolate grid w-full cursor-pointer grid-cols-[190px_minmax(0,1fr)_64px] items-baseline gap-7 px-[clamp(32px,7vw,120px)] py-[11px] text-left"
	onclick={() => onopen(draft)}
>
	<!-- Inset like the list's cursor highlight. -->
	<div
		class="pointer-events-none absolute inset-y-0 left-[calc(clamp(12px,3vw,72px)-12px)] right-[calc(clamp(32px,7vw,120px)-12px)] -z-10 rounded-[10px] group-hover/row:bg-bg-2"
		aria-hidden="true"
	></div>
	<span class="block truncate text-[14px] font-[450] text-ink-2">
		{#if failed}<span class="text-warn">Not sent</span>{:else if waiting}<span class="text-accent">Waiting to send</span>{:else if scheduled}<span class="text-accent">Scheduled</span>{:else}<span class="text-accent-2">Draft</span>{/if}{to && ` to ${to}`}
	</span>
	<div class="flex min-w-0 items-baseline overflow-hidden text-[14px]">
		<span class="max-w-[46%] shrink-0 truncate font-medium tracking-[-0.1px] text-ink-2">{draft.subject || "(no subject)"}</span>
		<span class="ml-3 flex-1 truncate text-ink-4">{text}</span>
	</div>
	<span class="text-right text-[11px] font-medium uppercase tracking-[0.45px] tabular-nums text-ink-4">
		{formatListDate(scheduled ? draft.scheduled_at! : draft.updated_at)}
	</span>
</button>
