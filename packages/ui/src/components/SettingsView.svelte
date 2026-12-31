<!-- Settings surface: one scrolling column of rows. macOS: Features/Settings/SettingsView.swift -->
<script lang="ts">
	import { onMount } from "svelte";

	import { UNDO_SEND_OPTIONS } from "../settings";
	import { closeSettings, connectAccount, disconnectAccount, getWorkspaceContext, updateSettings } from "../workspace";

	import AccountAvatar from "./AccountAvatar.svelte";
	import Icon from "./Icon.svelte";
	import PageBackButton from "./PageBackButton.svelte";
	import PageTitle from "./PageTitle.svelte";
	import SegmentedControl from "./SegmentedControl.svelte";
	import SettingsRow from "./SettingsRow.svelte";
	import SignatureEditor from "./SignatureEditor.svelte";
	import SnippetsSection from "./SnippetsSection.svelte";
	import Toggle from "./Toggle.svelte";

	const ws = getWorkspaceContext();

	const THEMES = [
		{ value: "dark", label: "Dark" },
		{ value: "light", label: "Light" },
	] as const;
	const UNDO_OPTIONS = UNDO_SEND_OPTIONS.map((seconds) => ({ value: seconds, label: `${seconds}s` }));

	let backButton: HTMLButtonElement | undefined = $state();
	let scrolled = $state(false);
	onMount(() => backButton?.focus());
</script>

{#snippet textButton(label: string, onclick: () => void)}
	<button
		type="button"
		{onclick}
		class="shrink-0 rounded-[6px] px-2 py-1 text-[13px] font-[450] text-ink-3 outline-none hover:bg-bg-3 hover:text-ink focus-visible:ring-2 focus-visible:ring-accent"
	>
		{label}
	</button>
{/snippet}

{#snippet heading(title: string)}
	<h2 class="mb-1 mt-10 text-[13px] font-semibold text-ink">{title}</h2>
{/snippet}

<div class="relative flex min-h-0 flex-1 flex-col overflow-hidden bg-bg font-sans">
	<PageBackButton bind:element={backButton} onclick={() => void closeSettings(ws)} label="Back" hint="Back  Esc" />

	<div
		onscroll={(event) => (scrolled = event.currentTarget.scrollTop > 0)}
		class="min-h-0 flex-1 overflow-y-auto px-8 pb-24"
	>
		<PageTitle title="Settings" {scrolled} />
		<div class="mx-auto w-full max-w-[680px] px-7">
			<h2 class="mb-1 mt-6 text-[13px] font-semibold text-ink">General</h2>
			<SettingsRow label="Theme">
				<SegmentedControl
					label="Theme"
					options={THEMES}
					value={ws.settings.theme}
					onchange={(theme) => void updateSettings(ws, { theme })}
				/>
			</SettingsRow>
			<SettingsRow label="Sender avatars" description="Show logos and avatars in the thread list">
				<Toggle label="Sender avatars" checked={ws.settings.sender_avatars} onchange={(sender_avatars) => void updateSettings(ws, { sender_avatars })} />
			</SettingsRow>
			<SettingsRow label="Notifications" description="Desktop alerts and a chime for new mail">
				<Toggle label="Notifications" checked={ws.settings.notifications} onchange={(notifications) => void updateSettings(ws, { notifications })} />
			</SettingsRow>

			<SettingsRow label="Block trackers" description="Stop senders from seeing when you open their email">
				<Toggle label="Block trackers" checked={ws.settings.block_trackers} onchange={(block_trackers) => void updateSettings(ws, { block_trackers })} />
			</SettingsRow>

			{@render heading("Writing")}
			<SettingsRow label="Autocomplete" description="Suggest the rest of your sentence as you type">
				<Toggle label="Autocomplete" checked={ws.settings.autocomplete} onchange={(autocomplete) => void updateSettings(ws, { autocomplete })} />
			</SettingsRow>
			<SettingsRow label="Undo send" description="How long you can take back a sent email">
				<SegmentedControl
					label="Undo send"
					options={UNDO_OPTIONS}
					value={ws.settings.undo_send}
					onchange={(undo_send) => void updateSettings(ws, { undo_send })}
				/>
			</SettingsRow>
			<SettingsRow label="View tracking" description="See when emails you send are viewed">
				<Toggle label="View tracking" checked={ws.settings.track_opens} onchange={(track_opens) => void updateSettings(ws, { track_opens })} />
			</SettingsRow>
			<SignatureEditor />
			<SnippetsSection />

			{@render heading("Accounts")}
			<p class="mb-1 text-[12.5px] text-ink-3">The top account sends new mail when you're viewing All. Drag accounts in the sidebar to reorder them.</p>
			{#each ws.accounts as account (account.id)}
				<div class="flex items-center gap-3 border-b border-line py-3">
					<AccountAvatar label={account.display_name || account.email} avatarUrl={account.avatar_url} class="size-8 text-[13px]" />
					<div class="min-w-0 flex-1">
						<p class="truncate text-[14px] font-[450] text-ink">{account.display_name || account.email}</p>
						{#if account.display_name}<p class="truncate text-[12.5px] text-ink-3">{account.email}</p>{/if}
					</div>
					{@render textButton("Sign out", () => void disconnectAccount(ws, account.id))}
				</div>
			{/each}
			<div class="border-b border-line py-3.5">
				<button
					type="button"
					onclick={() => void connectAccount(ws)}
					disabled={ws.accountConnectInFlight}
					class="flex h-8 items-center gap-2 rounded-[8px] border border-line px-3 text-[13px] font-[450] text-ink-2 outline-none hover:bg-bg-3 hover:text-ink focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
				>
					<Icon name="plus" size={14} class="text-ink-3" />
					Connect another account
				</button>
			</div>

			{@render heading("Shortcuts")}
			<SettingsRow label="Keyboard shortcuts" description="See every shortcut">
				{@render textButton("View", () => (ws.helpOpen = true))}
			</SettingsRow>
		</div>
	</div>
</div>
