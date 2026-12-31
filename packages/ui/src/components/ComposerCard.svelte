<!-- The draft card: inline under a thread for replies and forwards, or filling the new-message page. -->
<script lang="ts">
	import { onMount, tick } from "svelte";

	import type { Snippet } from "../core";
	import { core } from "../core";
	import {
		addComposerAttachments,
		changeComposerFrom,
		closeComposer,
		discardComposer,
		formatAttachmentSize,
		formatDateTime,
		getWorkspaceContext,
		insertSnippet,
		removeComposerAttachment,
		sendCurrentDraft,
		updateComposerDraft,
	} from "../workspace";
	import { tooltip } from "../tooltip.svelte";

	import AccountAvatar from "./AccountAvatar.svelte";
	import BodyField from "./BodyField.svelte";
	import Dropdown from "./Dropdown.svelte";
	import FormatBar, { type TextFormat } from "./FormatBar.svelte";
	import Icon from "./Icon.svelte";
	import RecipientInput from "./RecipientInput.svelte";

	interface Props {
		/** Under the thread in the reader, rather than a page of its own. */
		inline?: boolean;
	}

	let { inline = false }: Props = $props();

	const ws = getWorkspaceContext();

	let root = $state<HTMLElement | null>(null);
	let attachmentInput = $state<HTMLInputElement | null>(null);
	let snippetsOpen = $state(false);
	let bodyEl = $state<HTMLDivElement | null>(null);
	let body = $state<BodyField | null>(null);
	let formats = $state<TextFormat[]>([]);
	let toEl = $state<HTMLInputElement | null>(null);
	let ccEl = $state<HTMLInputElement | null>(null);
	let bccEl = $state<HTMLInputElement | null>(null);
	// Cc and Bcc stay folded until asked for (⌘⇧C, ⌘⇧B or the chevron), or until they hold an address.
	let ccOpen = $state(false);
	let bccOpen = $state(false);

	async function reveal(field: "cc" | "bcc") {
		if (field === "cc") ccOpen = true;
		else bccOpen = true;
		recipientsOpen = true;
		await tick();
		(field === "cc" ? ccEl : bccEl)?.focus();
	}

	async function revealBoth() {
		bccOpen = true;
		await reveal("cc");
	}

	function revealKeydown(event: KeyboardEvent) {
		if (!ws.composer || !(event.metaKey || event.ctrlKey) || !event.shiftKey || event.altKey) return;
		const key = event.key.toLowerCase();
		if (key !== "c" && key !== "b") return;
		event.preventDefault();
		void reveal(key === "c" ? "cc" : "bcc");
	}
	let recipientsOpen = $state(false);
	let names = $state("");

	const draft = $derived(ws.composer?.draft ?? null);
	const showCc = $derived(ccOpen || (draft?.cc.some((value) => value.trim()) ?? false));
	const showBcc = $derived(bccOpen || (draft?.bcc.some((value) => value.trim()) ?? false));
	const isReply = $derived(ws.composer?.mode === "Reply" || ws.composer?.mode === "ReplyAll");
	// Replies show "Draft to …" until opened; forwards and new mail need recipients up front.
	const showRecipients = $derived(!inline || !isReply || recipientsOpen || (draft?.to.length ?? 0) === 0);
	const fromAccount = $derived(ws.accounts.find((account) => account.id === draft?.account_id));
	const fromEmail = $derived(fromAccount?.email ?? "");

	let fromInput = $state<HTMLInputElement | null>(null);
	let fromQuery = $state("");
	let fromActive = $state(0);
	const fromMatches = $derived.by(() => {
		const typed = fromQuery.trim().toLowerCase();
		// Address matches first; a name can match every account.
		const byEmail = ws.accounts.filter((account) => account.email.toLowerCase().includes(typed));
		const byName = ws.accounts.filter(
			(account) => !byEmail.includes(account) && account.display_name.toLowerCase().includes(typed),
		);
		return [...byEmail, ...byName];
	});

	function toggleFrom() {
		if (ws.openMenu === "from") {
			ws.openMenu = null;
			return;
		}
		fromQuery = "";
		// Untyped, the chosen one is active, so Enter keeps it.
		fromActive = Math.max(0, ws.accounts.findIndex((account) => account.id === draft?.account_id));
		ws.openMenu = "from";
	}

	$effect(() => {
		if (ws.openMenu === "from") fromInput?.focus();
	});

	function chooseFrom(accountId: string) {
		ws.openMenu = null;
		if (accountId !== draft?.account_id) void changeComposerFrom(ws, accountId);
	}

	function fromKeydown(event: KeyboardEvent) {
		if (event.metaKey || event.ctrlKey) return;
		if ((event.key === "ArrowDown" || event.key === "ArrowUp") && fromMatches.length > 0) {
			event.preventDefault();
			const step = event.key === "ArrowDown" ? 1 : -1;
			fromActive = (fromActive + step + fromMatches.length) % fromMatches.length;
		} else if (event.key === "Enter" && fromMatches[fromActive]) {
			event.preventDefault();
			chooseFrom(fromMatches[fromActive].id);
		} else if (event.key === "Escape") {
			// Closes the menu, not the composer.
			event.preventDefault();
			event.stopPropagation();
			ws.openMenu = null;
		}
	}

	const toLine = $derived(draft?.to.join(", ") ?? "");
	$effect(() => {
		const line = toLine;
		void (async () => {
			const recipients = await core.splitRecipients(line);
			const parts = await Promise.all(recipients.map((recipient) => core.recipientParts(recipient)));
			if (line === toLine) names = parts.map((part) => part.full_name || part.email).join(", ");
		})();
	});

	// Replies start in the body; new mail and forwards start at the recipient.
	// Derived so edits and autosaves, which replace ws.composer, don't refocus.
	const focusTarget = $derived(ws.composer ? `${ws.composer.mode}:${ws.composer.draft.id}` : null);
	$effect(() => {
		if (!focusTarget) return;
		(isReply ? bodyEl : toEl)?.focus({ preventScroll: inline });
		const held = ws.heldKeys;
		ws.heldKeys = null;
		// Typed for real, so the field's own input handling and undo see it.
		if (held) document.execCommand("insertText", false, isReply ? held : held.replaceAll("\n", ", "));
	});

	onMount(() => {
		if (!inline) return;
		const smooth = !matchMedia("(prefers-reduced-motion: reduce)").matches;
		root?.scrollIntoView({ block: "end", behavior: smooth ? "smooth" : "auto" });
	});

	// Pictures in the quoted mail or the body show there, not as files; `index` stays the one in the draft.
	const files = $derived(
		(draft?.attachments ?? []).map((attachment, index) => ({ attachment, index })).filter(({ attachment }) => !attachment.source?.inline),
	);

	const hasFiles = (event: DragEvent) => event.dataTransfer?.types.includes("Files") ?? false;

	function dropFiles(event: DragEvent) {
		// A picture dragged within the message moves there.
		if (event.defaultPrevented || !hasFiles(event) || !event.dataTransfer?.files.length) return;
		event.preventDefault();
		void addComposerAttachments(ws, event.dataTransfer.files);
	}

	function pickSnippet(snippet: Snippet) {
		void insertSnippet(ws, snippet);
		snippetsOpen = false;
	}
</script>

<svelte:window onkeydown={revealKeydown} />

{#if ws.composer && draft}
	<section
		bind:this={root}
		aria-label={inline ? "Reply" : "New message"}
		ondragover={(event) => {
			if (hasFiles(event)) event.preventDefault();
		}}
		ondrop={dropFiles}
		class={["flex flex-col rounded-xl bg-bg-2 px-7 pb-4", inline ? "scroll-mb-24 pt-3.5" : "min-h-0 pt-4"]}
	>
		{#if inline}
			<div class="flex min-w-0 items-center gap-2">
				<button
					type="button"
					onclick={() => (recipientsOpen = !recipientsOpen)}
					use:tooltip={recipientsOpen ? "Hide recipients" : "Edit recipients"}
					aria-expanded={showRecipients}
					class="min-w-0 truncate text-left text-[15px] font-semibold"
				>
					<span class="text-accent-2">{ws.composer.mode === "Forward" ? "Forward" : "Draft"}</span>
					{#if names}<span class="text-ink">to {names}</span>{/if}
				</button>
				<button
					type="button"
					onclick={() => void closeComposer(ws)}
					use:tooltip={"Close and keep draft"}
					aria-label="Close"
					class="ml-auto grid size-6 shrink-0 place-items-center rounded text-ink-4 hover:bg-bg-3 hover:text-ink"
				>
					<Icon name="close" size={13} />
				</button>
			</div>
		{/if}

		{#if showRecipients}
			<div class={["flex flex-col", inline && "pt-2"]}>
				{#if ws.accounts.length > 1}
					<div class="flex items-center gap-3 py-1.5 text-[15px]">
						<span class="w-16 shrink-0 font-semibold text-ink-3">From</span>
						{#if draft.thread_id}
							<!-- Replies and forwards send from the account that received the thread. -->
							<span class="flex-1 text-ink-2">{fromEmail}</span>
						{:else}
							<!-- A visible switcher, so it's clear another account can send this (macOS: FromButton). -->
							<div class="relative min-w-0">
								<button
									type="button"
									aria-haspopup="menu"
									aria-expanded={ws.openMenu === "from"}
									use:tooltip={"Choose the account to send from"}
									class="flex h-8 max-w-full items-center gap-2 rounded-[8px] bg-bg-3 px-2.5 text-ink outline-none hover:bg-line active:scale-[0.97]"
									onclick={toggleFrom}
								>
									{#if fromAccount}
										<AccountAvatar
											label={fromAccount.display_name || fromAccount.email}
											avatarUrl={fromAccount.avatar_url}
											class="size-[18px] text-[9px]"
										/>
									{/if}
									<span class="truncate">{fromEmail}</span>
									<Icon name="updown" size={14} class="shrink-0 text-ink-4" />
								</button>
								<Dropdown id="from" align="left" width={300}>
									<!-- The search box takes the keyboard: ↑/↓ move, Enter picks. -->
									<input
										bind:this={fromInput}
										bind:value={fromQuery}
										oninput={() => (fromActive = 0)}
										onkeydown={fromKeydown}
										placeholder="Search accounts"
										aria-label="Search accounts"
										autocomplete="off"
										class="h-8 border-none bg-transparent px-2.5 text-[13px] text-ink outline-none placeholder:text-ink-4"
									/>
									<div class="-mx-1.5 my-1 h-px bg-line-2"></div>
									{#if fromMatches.length === 0}
										<span class="px-2.5 py-2 text-[13px] text-ink-4">No account matches</span>
									{/if}
									{#each fromMatches as account, i (account.id)}
										{@const on = account.id === draft.account_id}
										<button
											type="button"
											role="menuitemradio"
											aria-checked={on}
											onmouseenter={() => (fromActive = i)}
											onclick={() => chooseFrom(account.id)}
											class={[
												"flex w-full items-center gap-2.5 rounded-[7px] px-2.5 py-2 text-left text-[13px]",
												i === fromActive && "bg-bg-3",
												on ? "font-semibold text-ink" : "font-[450] text-ink-2",
											]}
										>
											<AccountAvatar label={account.display_name || account.email} avatarUrl={account.avatar_url} class="size-5 text-[10px]" />
											<span class="min-w-0 flex-1 truncate">{account.email}</span>
											{#if on}<Icon name="check" size={13} class="text-ink-3" />{/if}
										</button>
									{/each}
								</Dropdown>
							</div>
						{/if}
					</div>
				{/if}
				<div class="flex items-center gap-3 py-1.5 text-[15px]">
					<label for="composer-to" class="w-16 shrink-0 font-semibold text-ink-3">To</label>
					<RecipientInput
						id="composer-to"
						bind:input={toEl}
						value={toLine}
						onchange={(value) => updateComposerDraft(ws, { to: [value] })}
						placeholder="name@example.com"
					/>
					{#if !showCc || !showBcc}
						<button
							type="button"
							aria-label="Add Cc and Bcc"
							tabindex="-1"
							use:tooltip={"Cc  ⌘⇧C   ·   Bcc  ⌘⇧B"}
							class="grid size-[22px] shrink-0 place-items-center text-ink-4 hover:text-ink"
							onclick={() => void revealBoth()}
						>
							<Icon name="chevron" size={14} class="rotate-90" />
						</button>
					{/if}
				</div>
				{#if showCc}
					<label class="flex items-center gap-3 py-1.5 text-[15px]">
						<span class="w-16 shrink-0 font-semibold text-ink-3">Cc</span>
						<RecipientInput
							id="composer-cc"
							bind:input={ccEl}
							value={draft.cc.join(", ")}
							onchange={(value) => updateComposerDraft(ws, { cc: [value] })}
						/>
					</label>
				{/if}
				{#if showBcc}
					<label class="flex items-center gap-3 py-1.5 text-[15px]">
						<span class="w-16 shrink-0 font-semibold text-ink-3">Bcc</span>
						<RecipientInput
							id="composer-bcc"
							bind:input={bccEl}
							value={draft.bcc.join(", ")}
							onchange={(value) => updateComposerDraft(ws, { bcc: [value] })}
						/>
					</label>
				{/if}
				{#if !inline}
					<label class="flex items-center gap-3 py-1.5 text-[15px]">
						<span class="w-16 shrink-0 font-semibold text-ink-3">Subject</span>
						<input
							value={draft.subject}
							oninput={(event) => updateComposerDraft(ws, { subject: event.currentTarget.value })}
							class="flex-1 border-none bg-transparent text-ink outline-none placeholder:text-ink-4"
							placeholder="Subject"
						/>
					</label>
				{/if}
			</div>
		{/if}

		{#if files.length > 0}
			<div class="flex flex-wrap gap-2 pt-3">
				{#each files as { attachment, index } (index)}
					<span class="flex items-center gap-1.5 rounded-full border border-line bg-bg py-1 pl-3 pr-1 text-[11px]">
						<Icon name="paperclip" size={12} />
						<span class="max-w-[14rem] truncate text-ink">{attachment.filename}</span>
						<span class="text-ink-4">{formatAttachmentSize(attachment.size ?? 0)}</span>
						<button
							type="button"
							onclick={() => removeComposerAttachment(ws, index)}
							aria-label="Remove attachment"
							use:tooltip={"Remove attachment"}
							class="grid size-4 place-items-center rounded-full text-ink-3 hover:bg-line hover:text-ink"
						>
							<Icon name="close" size={11} />
						</button>
					</span>
				{/each}
			</div>
		{/if}

		{#key draft.id}
			<BodyField
				bind:this={body}
				bind:element={bodyEl}
				bind:formats
				html={draft.body_html}
				text={draft.body_text}
				attachments={draft.attachments}
				context={{ to: draft.to, account_id: draft.account_id, thread_id: draft.thread_id ?? undefined }}
				complete={ws.settings.autocomplete}
				{inline}
				oninserter={(insert) => (ws.insertInBody = insert)}
				onchange={({ html, text }) => updateComposerDraft(ws, { body_html: html, body_text: text })}
				onfiles={(files) => void addComposerAttachments(ws, files)}
			/>
		{/key}

		{#if draft.remind_at}
			<span class="mt-3 flex h-7 items-center self-start gap-1.5 rounded-full bg-bg-3 pl-2.5 pr-1 text-[12px] text-ink-2">
				<Icon name="alarm" size={12} class="text-ink-3" />
				Remind me {formatDateTime(draft.remind_at)} if no reply
				<button
					type="button"
					aria-label="Cancel reminder"
					onclick={() => updateComposerDraft(ws, { remind_at: undefined })}
					class="grid size-5 place-items-center rounded-full text-ink-4 hover:bg-line hover:text-ink"
				>
					<Icon name="close" size={10} />
				</button>
			</span>
		{/if}

		<div class="mt-3 flex flex-wrap items-center gap-x-4 gap-y-2 border-t border-line pt-3.5 text-[14px]">
			<!-- Send, with sending later and reminders behind the arrow (macOS: SendButton). -->
			<div class="relative">
				<div class="flex h-8 items-center rounded-full bg-accent text-white">
					<button
						type="button"
						onclick={() => void sendCurrentDraft(ws)}
						use:tooltip={"Send  ⌘⏎"}
						class="h-full rounded-l-full pl-4 pr-3 font-semibold hover:bg-white/10"
					>
						Send
					</button>
					<span class="h-4 w-px bg-white/30"></span>
					<button
						type="button"
						aria-label="More send options"
						aria-haspopup="menu"
						aria-expanded={ws.openMenu === "send"}
						onclick={() => (ws.openMenu = ws.openMenu === "send" ? null : "send")}
						class="grid h-full place-items-center rounded-r-full pl-2 pr-3 hover:bg-white/10"
					>
						<Icon name="chevron" size={12} class="rotate-90" />
					</button>
				</div>
				<Dropdown id="send" align="left" width={220} above>
					{#each [{ purpose: "send-later", icon: "clock", label: "Send later…" }, { purpose: "remind", icon: "alarm", label: "Remind me…" }] as const as option (option.purpose)}
						<button
							type="button"
							role="menuitem"
							onclick={() => {
								ws.openMenu = null;
								ws.whenPicker = option.purpose;
							}}
							class="flex w-full items-center gap-2.5 rounded-[7px] px-2.5 py-2 text-left text-[13px] font-[450] text-ink-2 hover:bg-bg-3 hover:text-ink"
						>
							<Icon name={option.icon} size={14} class="text-ink-3" />
							{option.label}
						</button>
					{/each}
				</Dropdown>
			</div>
			<FormatBar active={formats} onformat={(format) => body?.format(format)} />

			<div class="ml-auto flex items-center gap-1">
				{#if ws.snippets.length > 0}
					<div class="relative">
						<button
							type="button"
							onclick={() => (snippetsOpen = !snippetsOpen)}
							use:tooltip={"Insert snippet"}
							aria-label="Insert snippet"
							class="grid size-[30px] place-items-center rounded-[7px] text-ink-4 hover:text-ink"
						>
							<Icon name="draft" size={16} />
						</button>
						{#if snippetsOpen}
							<div
								class="absolute bottom-[calc(100%+8px)] right-0 z-50 flex w-56 flex-col gap-0.5 rounded-[10px] border border-line bg-panel p-1.5 shadow-[0_16px_40px_oklch(0.2_0.01_60_/_0.16)]"
							>
								{#each ws.snippets as snippet (snippet.id)}
									<button
										type="button"
										onclick={() => pickSnippet(snippet)}
										class="truncate rounded-[7px] px-2.5 py-2 text-left text-[13px] text-ink-2 hover:bg-bg-2 hover:text-ink"
									>
										{snippet.name}
									</button>
								{/each}
							</div>
						{/if}
					</div>
				{/if}
				<button
					type="button"
					onclick={() => attachmentInput?.click()}
					use:tooltip={"Attach files"}
					aria-label="Attach files"
					class="grid size-[30px] place-items-center rounded-[7px] text-ink-4 hover:text-ink"
				>
					<Icon name="paperclip" size={16} />
				</button>
				<button
					type="button"
					onclick={() => void discardComposer(ws)}
					use:tooltip={"Discard draft  ⌘⇧,"}
					aria-label="Discard draft"
					class="grid size-[30px] place-items-center rounded-[7px] text-ink-4 hover:text-ink"
				>
					<Icon name="trash" size={15} />
				</button>
			</div>
		</div>

		<input
			bind:this={attachmentInput}
			type="file"
			multiple
			class="hidden"
			onchange={(event) => {
				void addComposerAttachments(ws, event.currentTarget.files);
				event.currentTarget.value = "";
			}}
		/>
	</section>
{/if}
