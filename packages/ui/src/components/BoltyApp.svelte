<!-- Bolty workspace host: owns WorkspaceState + support state, wires loaders/actions/shortcuts, mounts the shell (Phase 2/6 cutover) -->
<script lang="ts">
	import { onMount } from "svelte";

	import { core, onEngineDown } from "../core";
	import { getUiPlatform } from "../platform";
	import { startGlobalPerformanceMonitoring } from "../performance";
	import { UI_SPEC } from "../ui-spec";
	import {
		clearFocusHistoryState,
		compose,
		connectAccount,
		createShortcutController,
		disconnectAccount,
		emptyStateCopy,
		createWorkspaceState,
		ensureSession,
		loadSettings,
		updateSettings,
		focusHistoryState,
		focusHistoryThread,
		focusHistoryWriteMode,
		getToastState,
		applySyncError,
		handleCoreEvent,
		loadThread,
		NO_FILTER,
		onConnectivityChange,
		openAuthTab,
		openDraft,
		openThread,
		openThreadAt,
		parseThreadKey,
		refresh,
		refreshSurfaceData,
		restoreListContext,
		scheduleSendAt,
		updateComposerDraft,
		selectView,
		showingView,
		setWorkspaceContext,
		threadKey,
		undoSend,
		UndoState,
		type SurfaceKind,
		type ThreadKey,
		type ViewId,
	} from "../workspace";

	import BulkBar from "./BulkBar.svelte";
	import CommandPalette, { type PaletteAction } from "./CommandPalette.svelte";
	import ComposerPane from "./ComposerPane.svelte";
	import EmptyState from "./EmptyState.svelte";
	import FocusView from "./FocusView.svelte";
	import HelpOverlay, { type HelpSection } from "./HelpOverlay.svelte";
	import SidepanelSurface from "./SidepanelSurface.svelte";
	import DraftRow from "./DraftRow.svelte";
	import InboxLoading from "./InboxLoading.svelte";
	import TooltipHost from "./TooltipHost.svelte";
	import ListView from "./ListView.svelte";
	import WhenDialog from "./WhenDialog.svelte";
	import SignInScreen from "./SignInScreen.svelte";
	import SettingsView from "./SettingsView.svelte";
	import ToastHost from "./ToastHost.svelte";
	import WorkspaceShell from "./WorkspaceShell.svelte";

	interface Props {
		surface?: SurfaceKind;
	}

	let { surface = "app" }: Props = $props();

	// svelte-ignore state_referenced_locally -- surface kind is fixed for the lifetime of the host
	const ws = setWorkspaceContext(createWorkspaceState(surface));
	const selection = ws.selection;
	const undo = new UndoState(() => ws.expectRestoredRows());
	const toast = getToastState();
	let restoringHistory = false;

	function goView(view: ViewId) {
		if (showingView(ws, view)) return;
		selection.clear();
		void selectView(ws, view);
	}

	// --- Theme ------------------------------------------------------------

	$effect(() => {
		// Read the source state directly so this effect reliably reruns when the
		// top-bar control changes the theme (rather than relying on a derived getter).
		if (!ws.settingsLoaded) return;
		document.documentElement.classList.toggle("dark", ws.settings.theme === "dark");
		// Read by theme-boot.js to paint before mount; the core's value stays the source of truth.
		localStorage.setItem("bolty.workspaceTheme", ws.settings.theme);
	});

	function toggleTheme() {
		void updateSettings(ws, { theme: ws.isDarkTheme ? "light" : "dark" });
	}

	// --- Focus navigation (shell owns surface switching) --------------------

	async function restoreList() {
		await restoreListContext(ws);
		ws.workspaceSurface = "list";
	}

	async function backToList() {
		if (surface === "app" && focusHistoryThread(window.history.state)) {
			// Escape/back-arrow must always exit immediately. Replacing the current
			// reader marker also prevents a retained dev/HMR history entry from
			// making history.back() a no-op or landing on another reader.
			window.history.replaceState(clearFocusHistoryState(window.history.state), "", window.location.href);
		}

		await restoreList();
	}

	function toggleAvatars() {
		void updateSettings(ws, { sender_avatars: !ws.settings.sender_avatars });
	}

	function toggleAutocomplete() {
		void updateSettings(ws, { autocomplete: !ws.settings.autocomplete });
	}

	const controller = createShortcutController({
		ws,
		selection,
		undo,
		goView,
		backToList,
		toggleTheme,
		toggleAvatars,
		toggleAutocomplete,
	});
	const unsentDrafts = $derived(ws.drafts.filter((draft) => draft.status !== "sent"));
	const signedOut = $derived(ws.signedOutAccounts[0] ?? null);

	// Keep focus navigation in the native browser history, so keyboard Return and
	// browser Back (including mouse buttons) travel between a message and its list.
	$effect(() => {
		if (
			surface !== "app" ||
			restoringHistory ||
			ws.workspaceSurface !== "focus" ||
			!ws.selectedThreadKey ||
			focusHistoryThread(window.history.state) === ws.selectedThreadKey
		) {
			return;
		}

		const state = focusHistoryState(window.history.state, ws.selectedThreadKey);
		if (focusHistoryWriteMode(window.history.state) === "replace") {
			// J/K changes the conversation inside the same reader session; it must
			// not create a stack of reader entries that Escape has to traverse.
			window.history.replaceState(state, "", window.location.href);
		} else {
			window.history.pushState(state, "", window.location.href);
		}
	});

	async function restoreHistoryFocus(key: ThreadKey) {
		restoringHistory = true;
		try {
			await loadThread(ws, key);
		} finally {
			restoringHistory = false;
		}
	}

	// --- Command palette (entries come from the shared UI spec) -------------

	const paletteCurrent = $derived(ws.threadDetail?.thread ?? ws.orderedThreads[ws.currentIndex] ?? null);

	// What read/unread would act on: the open thread, else the selection, else the cursor row.
	const paletteTargets = $derived.by(() => {
		if (ws.workspaceSurface === "focus" && ws.threadDetail) return [ws.threadDetail.thread];
		if (selection.count > 0) return ws.orderedThreads.filter((thread) => selection.has(threadKey(thread)));
		return paletteCurrent ? [paletteCurrent] : [];
	});
	const paletteAllRead = $derived(paletteTargets.every((thread) => !thread.unread));

	const paletteActions = $derived.by((): PaletteAction[] => {
		const actions: PaletteAction[] = [];
		for (const entry of UI_SPEC.palette) {
			if (entry.scope === "thread" && !paletteCurrent) continue;
			if (entry.action === (paletteAllRead ? "MarkRead" : "MarkUnread")) continue;
			if (entry.action === "FindInThread" && ws.workspaceSurface !== "focus") continue;
			if (entry.scope === "account" && !ws.activeAccount) continue;
			const on =
				(entry.action === "ToggleTheme" && ws.isDarkTheme) ||
				(entry.action === "ToggleAvatars" && ws.settings.sender_avatars) ||
				(entry.action === "ToggleAutocomplete" && ws.settings.autocomplete);
			actions.push({
				id: entry.id,
				label: on && entry.label_on ? entry.label_on : entry.label,
				group: entry.group || `On “${paletteCurrent?.subject.slice(0, 42) ?? ""}”`,
				keywords: entry.keywords,
				shortcut: entry.keys.length > 0 ? entry.keys : undefined,
				command: entry.action,
			});
		}
		return actions;
	});

	let labelQuery = $state("");
	$effect(() => {
		if (!ws.labelPickerOpen) labelQuery = "";
	});

	// User labels on the targets' accounts; checked when every target that can take it has it.
	// A name no label has yet adds a row to create it; the query as its keywords keeps it through the filter.
	const labelActions = $derived.by((): PaletteAction[] => {
		const labels = ws.mailboxes.flatMap((mailbox): PaletteAction[] => {
			if (mailbox.system) return [];
			const ids = paletteTargets.flatMap((thread) => {
				const ref = mailbox.label_refs.find((ref) => ref.account_id === thread.account_id);
				return ref ? [thread.label_ids.includes(ref.label_id)] : [];
			});
			if (ids.length === 0) return [];
			return [{ id: mailbox.id, label: mailbox.name, group: "", checked: ids.every(Boolean) }];
		});
		const name = labelQuery.trim();
		if (!name || labels.some((label) => label.label.toLowerCase() === name.toLowerCase())) return labels;
		return [...labels, { id: `create:${name}`, label: `Create label “${name}”`, group: "", keywords: labelQuery }];
	});

	async function queryPalette(query: string): Promise<PaletteAction[]> {
		if (ws.accounts.length === 0) return [];
		const page = await core.threads({ account_ids: [], mailbox: "all", filter: NO_FILTER, query, limit: 8, cursor: undefined });
		return [
			{ id: `search:${encodeURIComponent(query)}`, label: `Search all mail for “${query}”`, group: "Search" },
			...page.threads.map((result) => ({
				id: `thread:${threadKey(result)}`,
				label: result.subject || "(no subject)",
				detail: result.snippet,
				keywords: result.snippet,
				group: "Mail",
			})),
		];
	}

	async function runPaletteAction(action: PaletteAction) {
		ws.commandMenuOpen = false;
		if (action.command) {
			await controller.run(action.command);
			return;
		}
		// Split on the first colon only: account ids and thread keys contain colons.
		const separator = action.id.indexOf(":");
		const kind = action.id.slice(0, separator);
		const arg = action.id.slice(separator + 1);
		if (kind === "thread") {
			await openThread(ws, arg as ThreadKey);
		} else if (kind === "search") {
			await selectView(ws, "all", { search: decodeURIComponent(arg) });
		}
	}

	// --- Lifecycle (ported from WorkspaceApp onMount) --------------------------

	async function start() {
		if (await ensureSession(ws)) {
			await refreshSurfaceData(ws).catch((error) => applySyncError(ws, error, "Unable to load your mail."));
		}
	}

	// The toolbar popup and notifications link in via #thread=<ThreadKey> or #start=compose|search (appTabHash).
	function openLink() {
		const params = new URLSearchParams(window.location.hash.slice(1));
		const key = params.get("thread");
		const start = params.get("start");
		if (!key && !start) return;
		window.history.replaceState(window.history.state, "", window.location.pathname + window.location.search);
		if (!ws.isAuthenticated) return;
		if (key) void openThread(ws, key as ThreadKey);
		else if (start === "compose") void controller.run("Compose");
		else if (start === "search") void controller.run("OpenSearch");
	}

	onMount(() => {
		const stopPerformanceMonitoring = startGlobalPerformanceMonitoring({
			accountId: () => ws.activeAccountId,
			context: () => ({
				surface: ws.workspaceSurface,
				activeViewId: ws.activeViewId,
				threadId: ws.selectedThreadKey ? parseThreadKey(ws.selectedThreadKey).id : null,
				loadedThreadCount: ws.threads.length,
			}),
		});
		const handleVisibilityChange = () => {
			if (document.visibilityState === "visible") {
				refresh(ws);
			}
		};

		const handleConnectivityChange = () => {
			onConnectivityChange(ws);
		};

		const handlePopState = (event: PopStateEvent) => {
			const threadId = focusHistoryThread(event.state);
			if (threadId) {
				void restoreHistoryFocus(threadId);
				return;
			}

			void restoreList();
		};

		const unsubscribeCore = getUiPlatform().onCoreEvent((event) => handleCoreEvent(ws, event));
		const unsubscribeUpdate = getUiPlatform().onUpdateReady(() => (ws.updateReady = true));
		const unsubscribeEngineDown = onEngineDown((message) => (ws.engineDown = message));

		void (async () => {
			// A dropped link must not keep the app on "Opening Bolty".
			await loadSettings(ws).catch(() => undefined);
			await start();
			if (surface === "app") openLink();
			const url = new URL(window.location.href);
			const needsSignIn = !ws.isAuthenticated || ws.signedOutAccounts.length > 0;
			if (needsSignIn && !ws.accountsError && url.searchParams.has("auth")) {
				// Opened as the dedicated sign-in tab (?auth=1): start immediately, once, so a reload doesn't start it again.
				url.searchParams.delete("auth");
				history.replaceState(history.state, "", url);
				void connectAccount(ws, ws.signedOutAccounts[0]?.email);
			}
		})();

		if (surface === "app") {
			// Companion surfaces must not hijack global mail shortcuts (J/K, archive, etc.).
			window.addEventListener("keydown", controller.handleKeydown);
			document.addEventListener("paste", controller.handlePaste);
			window.addEventListener("popstate", handlePopState);
			window.addEventListener("hashchange", openLink);
		}
		window.addEventListener("online", handleConnectivityChange);
		window.addEventListener("offline", handleConnectivityChange);
		document.addEventListener("visibilitychange", handleVisibilityChange);

		return () => {
			stopPerformanceMonitoring();
			window.removeEventListener("keydown", controller.handleKeydown);
			document.removeEventListener("paste", controller.handlePaste);
			window.removeEventListener("popstate", handlePopState);
			window.removeEventListener("hashchange", openLink);
			window.removeEventListener("online", handleConnectivityChange);
			window.removeEventListener("offline", handleConnectivityChange);
			document.removeEventListener("visibilitychange", handleVisibilityChange);
			unsubscribeCore();
			unsubscribeUpdate();
			unsubscribeEngineDown();
		};
	});
</script>

{#if ws.authLoading}
	<div class="app-root relative h-screen"><InboxLoading label="Opening Bolty" contained /></div>
{:else if ws.engineDown || (ws.accountsError && ws.accounts.length === 0)}
	<div class="app-root flex h-screen bg-bg">
		<!-- Accounts are read from the local database, so failing to load them means the engine itself is broken. -->
		<EmptyState
			title="Bolty couldn’t start"
			body={ws.engineDown ?? ws.accountsError ?? ""}
			action={{ label: "Restart Bolty", run: () => void getUiPlatform().restartEngine() }}
		/>
	</div>
{:else if !ws.isAuthenticated}
	<SignInScreen
		{signedOut}
		connecting={ws.accountConnectInFlight}
		error={ws.bannerTone === "error" ? ws.syncMessage : null}
		onconnect={() => void (surface === "sidepanel" ? openAuthTab() : connectAccount(ws, signedOut?.email))}
		oncancel={() => void core.cancelConnect()}
		onremove={(accountId) => void disconnectAccount(ws, accountId)}
	/>
{:else if surface === "sidepanel"}
	<SidepanelSurface />
{:else}
	<WorkspaceShell>
		{#if ws.workspaceSurface === "settings"}
			<SettingsView />
		{:else if ws.showBootstrapLoading}
			<InboxLoading phase={ws.bootstrapProgress?.phase} />
		{:else if ws.workspaceSurface === "compose" && ws.composer}
			<ComposerPane />
		{:else if ws.workspaceSurface === "focus"}
			<FocusView onback={() => void backToList()} onaction={(command) => void controller.run(command)} />
		{:else if ws.activeViewId === "drafts"}
			<!-- Drafts surface: drafts are DraftRecords, not threads, so they get their own list. -->
			<div class="flex-1 overflow-y-auto font-sans">
				{#if unsentDrafts.length === 0}
					<EmptyState {...emptyStateCopy("drafts", "")} />
				{:else}
					<!-- The same rows as the inbox's drafts. -->
					<div class="pt-1 pb-6">
						{#each unsentDrafts as draft (draft.id)}
							<DraftRow {draft} onopen={(d) => void openDraft(ws, d)} />
						{/each}
					</div>
				{/if}
			</div>
		{:else}
			<ListView
				{selection}
				onOpenThread={(index) => void openThreadAt(ws, index)}
				onAction={(_, command) => void controller.run(command)}
			/>
		{/if}

		{#snippet bottom()}
			{#if ws.undoSendDraftId}
				<div class="flex items-center gap-3 whitespace-nowrap rounded-full border border-line bg-panel px-4 py-2 font-sans text-[13px] text-ink" style="box-shadow: 0 8px 24px oklch(0.2 0.01 60 / 0.18);">
					<span>Email sent</span>
					<button type="button" class="rounded-full border border-line px-3 py-1 text-[12px] font-semibold hover:bg-bg-2" onclick={() => void undoSend(ws)}>
						Undo
					</button>
				</div>
			{/if}
			<ToastHost {undo} />
			<!-- Always the bar's height, so revealing it doesn't shift what's above. -->
			<div class="h-[46px]">
				{#if ws.workspaceSurface === "list"}
					<BulkBar
						count={selection.count}
						allRead={ws.orderedThreads.every((thread) => !thread.unread || !selection.has(threadKey(thread)))}
						onarchive={() => void controller.runBulk("Archive")}
						onmarkread={() => void controller.runBulk("MarkRead")}
						onmarkunread={() => void controller.runBulk("MarkUnread")}
						onsnooze={() => (ws.whenPicker = "snooze")}
						ondelete={() => void controller.runBulk("Trash")}
						onstar={() => void controller.runBulk("Star")}
						onclear={() => selection.clear()}
					/>
				{/if}
			</div>
		{/snippet}

		{#snippet overlays()}
			{#if ws.commandMenuOpen}
				<CommandPalette
					actions={paletteActions}
					onquery={queryPalette}
					onrun={(action) => void runPaletteAction(action)}
					onclose={() => (ws.commandMenuOpen = false)}
				/>
			{/if}

			{#if ws.labelPickerOpen}
				<CommandPalette
					bind:query={labelQuery}
					actions={labelActions}
					title={{ icon: "label", text: "Add or remove label" }}
					placeholder="Find a label…"
					hints={["↑↓ choose", "↵ add or remove"]}
					onrun={(action) => {
						if (action.id.startsWith("create:")) return void controller.createLabel(action.id.slice("create:".length));
						const label = ws.mailboxes.find((mailbox) => mailbox.id === action.id);
						if (label) void controller.toggleLabel(label);
					}}
					onclose={() => (ws.labelPickerOpen = false)}
				/>
			{/if}

			{#if ws.helpOpen}
				<HelpOverlay shortcuts={UI_SPEC.help} onclose={() => (ws.helpOpen = false)} />
			{/if}

			{#if ws.whenPicker}
				<WhenDialog
					purpose={ws.whenPicker}
					onpick={(at, kind) => {
						if (ws.whenPicker === "snooze") void controller.snooze(at, kind);
						else if (ws.whenPicker === "remind") updateComposerDraft(ws, { remind_at: at });
						else void scheduleSendAt(ws, at);
					}}
					onclose={() => (ws.whenPicker = null)}
				/>
			{/if}
		{/snippet}
	</WorkspaceShell>
{/if}
<TooltipHost />
