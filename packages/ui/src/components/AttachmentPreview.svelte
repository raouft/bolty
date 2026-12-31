<!-- Shows a message's files over the app (macOS: Quick Look, AttachmentRow in FocusView.swift). Its keys are in shortcuts.ts. -->
<script lang="ts">
	import { onMount } from "svelte";

	import { core, type Attachment } from "../core";
	import { tooltip } from "../tooltip.svelte";
	import { downloadAttachment, formatAttachmentSize, getWorkspaceContext, previewKind } from "../workspace";
	import Icon from "./Icon.svelte";

	interface Props {
		files: Attachment[];
		index: number;
	}

	let { files, index }: Props = $props();

	/** Longer text files are cut here; the whole file is a download away. */
	const TEXT_LIMIT = 500_000;

	const ws = getWorkspaceContext();
	const file = $derived(files[index]);
	const view = $derived(previewKind(file.filename, file.mime_type));

	let dialog: HTMLDivElement;
	let shown = $state<{ url: string; text: string } | null>(null);
	let failed = $state<"load" | "show" | null>(null);

	$effect(() => {
		const { account_id, message_id, attachment_id } = file;
		const type = view?.type;
		shown = null;
		failed = null;
		if (!type || !attachment_id) return;

		let current = true;
		let url = "";
		core.attachment(account_id, message_id, attachment_id).then(
			(bytes) => {
				if (!current) return;
				const data = bytes as Uint8Array<ArrayBuffer>;
				if (view?.kind === "text") {
					const text = new TextDecoder().decode(data.subarray(0, TEXT_LIMIT));
					shown = { url: "", text: data.length > TEXT_LIMIT ? `${text}\n…` : text };
				} else {
					url = URL.createObjectURL(new Blob([data], { type }));
					shown = { url, text: "" };
				}
			},
			() => current && (failed = "load"),
		);
		return () => {
			current = false;
			if (url) URL.revokeObjectURL(url);
		};
	});

	const close = () => (ws.attachmentPreview = null);
	const show = (to: number) => (ws.attachmentPreview = { files, index: to });

	onMount(() => {
		const before = document.activeElement as HTMLElement | null;
		dialog.focus();
		return () => {
			// The thread can close underneath, and must not leave the app's keys off.
			ws.attachmentPreview = null;
			before?.focus({ preventScroll: true });
		};
	});
</script>

{#snippet button(icon: "chevron" | "download" | "close", label: string, onclick: () => void, options: { disabled?: boolean; back?: boolean } = {})}
	<button
		type="button"
		{onclick}
		disabled={options.disabled}
		class="grid size-7 shrink-0 place-items-center rounded-[7px] text-ink-4 enabled:hover:bg-bg-3 enabled:hover:text-ink disabled:opacity-40"
		aria-label={label}
		use:tooltip={label}
	>
		<Icon name={icon} size={15} class={options.back ? "rotate-180" : ""} />
	</button>
{/snippet}

<div
	class="fixed inset-0 z-[200] grid place-items-center"
	style="background: oklch(0.22 0.008 60 / 0.45); animation: fadein 180ms ease;"
	onclick={close}
	role="presentation"
>
	<!-- svelte-ignore a11y_click_events_have_key_events -->
	<div
		bind:this={dialog}
		class="flex h-[90vh] w-[min(1000px,94vw)] flex-col overflow-hidden rounded-[12px] border border-line bg-panel font-sans outline-none"
		style="box-shadow: 0 24px 60px oklch(0.2 0.01 60 / 0.25);"
		onclick={(event) => event.stopPropagation()}
		role="dialog"
		aria-modal="true"
		aria-label={file.filename}
		tabindex="-1"
	>
		<div class="flex items-center gap-1 border-b border-line py-2 pl-4 pr-2.5">
			<span class="min-w-0 truncate text-[13px] font-medium text-ink">{file.filename}</span>
			<span class="ml-1.5 flex-1 shrink-0 text-[11.5px] text-ink-4">{formatAttachmentSize(file.size)}</span>
			{#if files.length > 1}
				{@render button("chevron", "Previous  ←", () => show(index - 1), { disabled: index === 0, back: true })}
				<span class="text-[11.5px] tabular-nums text-ink-4">{index + 1} of {files.length}</span>
				{@render button("chevron", "Next  →", () => show(index + 1), { disabled: index === files.length - 1 })}
			{/if}
			{@render button("download", "Download", () => void downloadAttachment(ws, file))}
			{@render button("close", "Close  Esc", close)}
		</div>

		<div class="grid min-h-0 flex-1 bg-bg-2">
			{#if !view || failed}
				<div class="flex flex-col items-center gap-3 place-self-center text-[13px] text-ink-3">
					{failed === "load" ? "Couldn’t load this file." : "No preview for this file."}
					<button
						type="button"
						onclick={() => void downloadAttachment(ws, file)}
						class="rounded-lg border border-line bg-panel px-3.5 py-2 text-ink-2 hover:bg-bg-3">Download</button
					>
				</div>
			{:else if !shown}
				<span class="place-self-center text-[13px] text-ink-4">Loading…</span>
			{:else if view.kind === "image"}
				<img
					src={shown.url}
					alt={file.filename}
					class="max-h-full min-h-0 max-w-full place-self-center object-contain"
					onerror={() => (failed = "show")}
				/>
			{:else if view.kind === "pdf"}
				<!-- Without the viewer's own toolbar, which repeats this one and names the file after its blob. -->
				<iframe src={`${shown.url}#toolbar=0&navpanes=0`} title={file.filename} class="size-full border-0"></iframe>
			{:else if view.kind === "text"}
				<pre class="overflow-auto whitespace-pre-wrap p-6 font-mono text-[12.5px] leading-relaxed text-ink-2 [overflow-wrap:anywhere]">{shown.text}</pre>
			{:else if view.kind === "audio"}
				<audio src={shown.url} controls class="w-[min(420px,80%)] place-self-center" onerror={() => (failed = "show")}></audio>
			{:else}
				<!-- svelte-ignore a11y_media_has_caption -->
				<video src={shown.url} controls class="max-h-full min-h-0 max-w-full place-self-center" onerror={() => (failed = "show")}></video>
			{/if}
		</div>
	</div>
</div>
