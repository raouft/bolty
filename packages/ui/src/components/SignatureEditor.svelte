<!-- Signature editor for Settings: saves on blur and after 600 ms idle. macOS: SignatureEditor in Features/Settings/SettingsView.swift -->
<script lang="ts">
	import { onDestroy } from "svelte";

	import { core } from "../core";
	import { getToastState, getWorkspaceContext, sanitizeUserFacingErrorMessage } from "../workspace";
	import { applyLoad, isDirty, saveBuffer, type SignatureBuffer } from "../workspace/signature-buffer";

	import AccountAvatar from "./AccountAvatar.svelte";
	import Dropdown from "./Dropdown.svelte";
	import Icon from "./Icon.svelte";
	import SettingsRow from "./SettingsRow.svelte";

	const SAVE_IDLE_MS = 600;
	const HINT_MS = 1500;

	const ws = getWorkspaceContext();

	// Pinned at mount; only the picker moves it, after flushing, so a default-account change elsewhere can't swap the buffer.
	let pickedId = $state<string | null>(ws.activeAccountId);
	const account = $derived(ws.accounts.find((candidate) => candidate.id === pickedId) ?? ws.activeAccount);

	let buffer = $state<SignatureBuffer | null>(null);
	let hint = $state(false);
	let idleTimer: ReturnType<typeof setTimeout> | null = null;
	let hintTimer: ReturnType<typeof setTimeout> | null = null;

	// Editable only once the selected account's signature has loaded into the buffer.
	const ready = $derived(buffer !== null && buffer.accountId === account?.id);

	// Another UI's edit lands here unless this editor has unsaved typing of its own.
	$effect(() => {
		const id = account?.id ?? null;
		void ws.settingsRevision;
		if (!id) return;
		void core.signature(id).then(async (stored) => {
			if (buffer && buffer.accountId !== id && isDirty(buffer)) await flush();
			buffer = applyLoad(buffer, account?.id ?? null, id, stored);
		}).catch(() => undefined);
	});

	/** Saves the buffer to its own account; false when the write failed and the buffer stays dirty. */
	async function flush(): Promise<boolean> {
		if (idleTimer) clearTimeout(idleTimer);
		idleTimer = null;
		const snapshot = buffer;
		if (!snapshot || !isDirty(snapshot)) return true;
		try {
			const saved = await saveBuffer(snapshot);
			if (buffer?.accountId === saved.accountId) buffer = { ...buffer, saved: saved.saved };
		} catch (error) {
			getToastState().show({
				message: `Couldn’t save signature: ${sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error))}`,
				undoable: false,
			});
			return false;
		}
		hint = true;
		if (hintTimer) clearTimeout(hintTimer);
		hintTimer = setTimeout(() => (hint = false), HINT_MS);
		return true;
	}

	function oninput(event: Event & { currentTarget: HTMLTextAreaElement }) {
		if (!buffer) return;
		buffer = { ...buffer, text: event.currentTarget.value };
		if (idleTimer) clearTimeout(idleTimer);
		idleTimer = setTimeout(() => void flush(), SAVE_IDLE_MS);
	}

	async function pick(id: string) {
		ws.openMenu = null;
		if (await flush()) pickedId = id;
	}

	onDestroy(() => {
		void flush();
		if (hintTimer) clearTimeout(hintTimer);
	});
</script>

<SettingsRow label="Signature">
	<span class={["text-[12px] text-ink-3 transition-opacity duration-200 motion-reduce:transition-none", hint ? "opacity-100" : "opacity-0"]} role="status">Saved</span>
	{#snippet below()}
		<div class="mt-3 grid gap-2.5">
			{#if ws.accounts.length > 1 && account}
				<div class="relative justify-self-start">
					<button
						type="button"
						aria-haspopup="menu"
						aria-expanded={ws.openMenu === "signature-account"}
						onclick={() => (ws.openMenu = ws.openMenu === "signature-account" ? null : "signature-account")}
						class="flex h-8 max-w-[320px] items-center gap-2 rounded-[8px] border border-line px-2.5 text-[13px] text-ink-2 outline-none hover:bg-bg-3 focus-visible:ring-2 focus-visible:ring-accent"
					>
						<AccountAvatar label={account.display_name || account.email} avatarUrl={account.avatar_url} class="size-[18px] text-[9px]" />
						<span class="truncate">{account.email}</span>
						<Icon name="updown" size={14} class="shrink-0 text-ink-4" />
					</button>
					<Dropdown id="signature-account" align="left" width={300}>
						{#each ws.accounts as option (option.id)}
							<button
								type="button"
								role="menuitemradio"
								aria-checked={option.id === account.id}
								onclick={() => void pick(option.id)}
								class={[
									"flex w-full items-center gap-2.5 rounded-[7px] px-2.5 py-2 text-left text-[13px]",
									option.id === account.id ? "bg-bg-3 font-semibold text-ink" : "font-[450] text-ink-2 hover:bg-bg-3",
								]}
							>
								<AccountAvatar label={option.display_name || option.email} avatarUrl={option.avatar_url} class="size-5 text-[10px]" />
								<span class="min-w-0 flex-1 truncate">{option.email}</span>
								{#if option.id === account.id}<Icon name="check" size={13} class="text-ink-3" />{/if}
							</button>
						{/each}
					</Dropdown>
				</div>
			{/if}
			<textarea
				rows={5}
				aria-label="Signature"
				placeholder="Add a signature, added to new emails"
				value={buffer?.text ?? ""}
				disabled={!ready}
				{oninput}
				onblur={() => void flush()}
				class="min-h-[120px] w-full resize-y rounded-[8px] border border-line bg-bg-2 px-3 py-2.5 text-[13.5px] leading-relaxed text-ink outline-none placeholder:text-ink-4 focus:border-accent disabled:opacity-60"
			></textarea>
		</div>
	{/snippet}
</SettingsRow>
