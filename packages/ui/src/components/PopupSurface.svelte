<!-- Toolbar popup: quick glance at unread inbox mail across accounts; full triage lives in the app tab -->
<script lang="ts">
	import { onMount, tick } from "svelte";
	import { cubicOut } from "svelte/easing";
	import { SvelteMap, SvelteSet } from "svelte/reactivity";
	import { slide } from "svelte/transition";

	import { core, type AccountSummary, type SyncState, type ThreadAction, type ThreadDetail, type ThreadSummary } from "../core";
	import { getUiPlatform, type AppTabOptions } from "../platform";
	import { parseSettings } from "../settings";
	import { commandForKey, viewSpec } from "../ui-spec";
	import {
		createMessageCopier,
		formatListDate,
		getToastState,
		hasTextSelection,
		selectEmailText,
		NO_FILTER,
		sanitizeUserFacingErrorMessage,
		SelectionState,
		senderKey,
		threadKey,
		type ThreadKey,
		UndoState,
	} from "../workspace";
	import { tooltip } from "../tooltip.svelte";

	import Backdrop from "./Backdrop.svelte";
	import BoltySymbol from "./BoltySymbol.svelte";
	import Icon from "./Icon.svelte";
	import PopupThreadPreview from "./PopupThreadPreview.svelte";
	import SenderAvatar from "./SenderAvatar.svelte";
	import ToastHost from "./ToastHost.svelte";
	import TooltipHost from "./TooltipHost.svelte";

	// Matches the toolbar badge's count (background.ts).
	const LIMIT = 100;
	const headerActionClass = "grid size-9 shrink-0 place-items-center rounded-lg text-ink-3 hover:bg-bg-2 hover:text-ink";
	type PopupAction = "Archive" | "Trash" | "MarkRead" | "MarkUnread";
	// Same labels as the app's shortcut controller.
	const ACTION_TOAST_LABEL: Record<PopupAction, string> = {
		Archive: "Archived",
		Trash: "Moved to Trash",
		MarkRead: "Marked read",
		MarkUnread: "Marked unread",
	};
	const undo = new UndoState();
	const toast = getToastState();
	// The popup has no composer, so the toast leaves out the ⌘V hint.
	const copier = createMessageCopier({ pasteHint: false });
	const rowActionClass = "grid size-8 place-items-center rounded-lg bg-bg-2 text-ink-3 hover:bg-bg-3 hover:text-ink";

	let accounts = $state<AccountSummary[]>([]);
	let threads = $state<ThreadSummary[]>([]);
	let loaded = $state(false);
	let error = $state<string | null>(null);
	let dark = $state(false);
	let blockTrackers = $state(true);
	let previewing = $state.raw<ThreadSummary | null>(null);
	let previewDetail = $state.raw<ThreadDetail | null>(null);
	// Threads marked read or unread here stay listed with their new state until the popup closes.
	const toggled = new SvelteMap<ThreadKey, ThreadSummary>();
	// Rows leave at once on archive / delete; the reload confirms it.
	const leaving = new SvelteSet<ThreadKey>();
	const selection = new SelectionState();

	const descending = (left: string, right: string) => (left < right ? 1 : left > right ? -1 : 0);
	// The engine's order, so rows put back on undo land where a reload would put them.
	const compareThreads = (left: ThreadSummary, right: ThreadSummary) =>
		right.last_message_at - left.last_message_at ||
		descending(left.account_id, right.account_id) ||
		descending(left.id, right.id);

	// ⌘F / Ctrl+F / "/" filters the listed mail in place.
	let searching = $state(false);
	let query = $state("");
	let searchInput = $state<HTMLInputElement | null>(null);
	const needle = $derived(query.trim().toLowerCase());
	const matches = (thread: ThreadSummary) =>
		!needle ||
		[thread.sender.full_name, thread.sender.email, thread.subject, thread.snippet].some((text) =>
			text?.toLowerCase().includes(needle),
		);

	const visible = $derived(
		[...threads.filter((thread) => !toggled.has(threadKey(thread))), ...toggled.values()]
			.filter((thread) => !leaving.has(threadKey(thread)) && matches(thread))
			.sort(compareThreads),
	);
	const groups = $derived(
		accounts
			.map((account) => ({ account, threads: visible.filter((thread) => thread.account_id === account.id) }))
			// With several accounts each keeps its header, so an account with no unread mail still shows.
			.filter((group) => (accounts.length > 1 && !needle) || group.threads.length > 0 || group.account.needs_sign_in),
	);
	// Rows in on-screen order, for j/k.
	const ordered = $derived(groups.flatMap((group) => group.threads));
	let cursorKey = $state<ThreadKey | null>(null);
	const cursor = $derived(ordered.find((thread) => threadKey(thread) === cursorKey) ?? ordered[0] ?? null);
	const selected = $derived(ordered.filter((thread) => selection.has(threadKey(thread))));
	const unreadCount = $derived(visible.filter((thread) => thread.unread).length);
	const countLabel = $derived(unreadCount >= LIMIT ? `${LIMIT - 1}+` : String(unreadCount));

	let loading: Promise<void> | null = null;
	let stale = false;

	async function fetchUnread() {
		const [nextAccounts, page] = await Promise.all([
			core.accounts(),
			core.threads({
				account_ids: [],
				mailbox: viewSpec("inbox").mailbox,
				filter: { ...NO_FILTER, unread: true },
				query: undefined,
				limit: LIMIT,
				cursor: undefined,
			}),
		]);
		accounts = nextAccounts;
		threads = page.threads;
		error = null;
	}

	// Sync emits bursts of change events; coalesce them into one reload at a time.
	function reload() {
		if (loading) {
			stale = true;
			return loading;
		}
		loading = (async () => {
			do {
				stale = false;
				await fetchUnread();
			} while (stale);
		})()
			.catch(fail)
			.finally(() => {
				loaded = true;
				loading = null;
				void tick().then(() => (settled = true));
			});
		return loading;
	}

	// Spins until every account reports back from the forced sync, and at least briefly so a quick one still shows.
	const MIN_SPIN_MS = 600;
	const MAX_SPIN_MS = 15_000;
	let refreshing = $state(false);
	let refreshStarted = 0;
	let refreshTimer: ReturnType<typeof setTimeout> | undefined;
	const awaitingSync = new Set<string>();
	let refreshError: string | null = null;

	function forceRefresh() {
		if (refreshing) return;
		for (const account of accounts) if (!account.needs_sign_in) awaitingSync.add(account.id);
		if (awaitingSync.size === 0) {
			error = accounts.length > 1 ? "Sign in again to refresh your accounts." : "Sign in again to refresh.";
			return;
		}
		refreshing = true;
		refreshStarted = Date.now();
		clearTimeout(refreshTimer);
		refreshTimer = setTimeout(finishRefresh, MAX_SPIN_MS);
		core.refresh().catch((cause: unknown) => {
			fail(cause);
			finishRefresh();
		});
	}

	function onSyncState(state: SyncState) {
		if (!refreshing || state.status === "syncing" || state.status === "queued") return;
		awaitingSync.delete(state.account_id);
		if (state.status === "error" && state.last_error) refreshError = state.last_error;
		if (awaitingSync.size > 0) return;
		clearTimeout(refreshTimer);
		refreshTimer = setTimeout(finishRefresh, Math.max(0, MIN_SPIN_MS - (Date.now() - refreshStarted)));
	}

	function finishRefresh() {
		clearTimeout(refreshTimer);
		awaitingSync.clear();
		refreshing = false;
		const failed = refreshError;
		refreshError = null;
		void reload().then(() => {
			if (failed) fail(failed);
		});
	}

	// Same as the app's Sign out; the AccountsChanged event reloads the list.
	async function removeAccount(account: AccountSummary) {
		try {
			await core.disconnectAccount(account.id);
			toast.show({ message: `Removed ${account.email}`, undoable: false });
		} catch (cause) {
			fail(cause);
		}
	}

	function fail(cause: unknown) {
		error = sanitizeUserFacingErrorMessage(cause instanceof Error ? cause.message : String(cause));
	}

	// One engine call per account.
	async function performOn(targets: ThreadSummary[], action: ThreadAction) {
		const byAccount = new Map<string, string[]>();
		for (const thread of targets) byAccount.set(thread.account_id, [...(byAccount.get(thread.account_id) ?? []), thread.id]);
		await Promise.all([...byAccount].map(([accountId, ids]) => core.perform(accountId, ids, action)));
	}

	async function setUnread(targets: ThreadSummary[], unread: boolean) {
		const previous = targets.map((thread) => toggled.get(threadKey(thread)));
		for (const thread of targets) toggled.set(threadKey(thread), { ...thread, unread });
		try {
			await performOn(targets, unread ? "MarkUnread" : "MarkRead");
			return true;
		} catch (cause) {
			targets.forEach((thread, index) => {
				const before = previous[index];
				if (before) toggled.set(threadKey(thread), before);
				else toggled.delete(threadKey(thread));
			});
			fail(cause);
			return false;
		}
	}

	async function remove(targets: ThreadSummary[], action: ThreadAction) {
		const keys = new Set(targets.map(threadKey));
		if (cursor && keys.has(threadKey(cursor))) {
			const index = ordered.indexOf(cursor);
			const next =
				ordered.slice(index + 1).find((thread) => !keys.has(threadKey(thread))) ??
				ordered
					.slice(0, index)
					.reverse()
					.find((thread) => !keys.has(threadKey(thread)));
			cursorKey = next ? threadKey(next) : null;
		}
		for (const key of keys) leaving.add(key);
		try {
			await performOn(targets, action);
			for (const key of keys) toggled.delete(key);
			await reload();
			return true;
		} catch (cause) {
			fail(cause);
			return false;
		} finally {
			for (const key of keys) leaving.delete(key);
		}
	}

	/** Applies the action; undo and the toast only appear once it succeeded (as in the app). */
	async function apply(targets: ThreadSummary[], action: PopupAction, commandZ = false) {
		const done =
			action === "Archive" || action === "Trash"
				? await remove(targets, action)
				: await setUnread(targets, action === "MarkUnread");
		if (!done) return;
		const label = ACTION_TOAST_LABEL[action];
		undo.push({ label, at: Date.now(), undo: () => revert(targets, action) });
		toast.show({
			message: targets.length > 1 ? `${label} · ${targets.length} conversations` : label,
			undoable: true,
			action: commandZ ? undefined : { label: "Undo", run: () => void runUndo() },
		});
	}

	async function revert(targets: ThreadSummary[], action: PopupAction) {
		if (action === "MarkRead" || action === "MarkUnread") {
			await setUnread(targets, action === "MarkRead");
			return;
		}
		try {
			await performOn(targets, action === "Archive" ? "MoveToInbox" : "Restore");
			// Restored rows come back as they were, read or not, until the popup closes.
			for (const thread of targets) toggled.set(threadKey(thread), thread);
			await reload();
		} catch (cause) {
			fail(cause);
		}
	}

	async function runUndo() {
		toast.dismiss();
		await undo.undoLast();
	}

	// Actions apply to the open thread, else the selection, else the cursor row.
	function act(action: PopupAction, commandZ = false) {
		const targets = previewing ? [previewing] : selected.length > 0 ? selected : cursor ? [cursor] : [];
		if (previewing) closePreview();
		else selection.clear();
		if (targets.length > 0) void apply(targets, action, commandZ);
	}

	function clickRow(event: MouseEvent, thread: ThreadSummary) {
		const index = ordered.indexOf(thread);
		cursorKey = threadKey(thread);
		if (event.shiftKey && selection.lastAnchor != null) {
			selection.selectRange(selection.lastAnchor, index, ordered);
		} else if (event.metaKey || event.ctrlKey) {
			selection.toggle(threadKey(thread), index);
		} else if (selection.count > 0) {
			selection.toggle(threadKey(thread), index);
		} else {
			void preview(thread);
		}
	}

	// Reading in place marks the thread read, as opening it in the app does.
	async function preview(thread: ThreadSummary) {
		cursorKey = threadKey(thread);
		previewing = thread;
		previewDetail = null;
		if (thread.unread) void setUnread([thread], false);
		try {
			const detail = await core.thread(thread.account_id, thread.id);
			if (previewing === thread) previewDetail = detail;
		} catch (cause) {
			fail(cause);
		}
	}

	function closePreview() {
		previewing = null;
		previewDetail = null;
		holdStill();
	}

	async function openSearch() {
		if (previewing) closePreview();
		selection.clear();
		searching = true;
		await tick();
		searchInput?.select();
	}

	function closeSearch() {
		holdStill();
		searching = false;
		query = "";
	}

	function onSearchKeydown(event: KeyboardEvent) {
		if (event.key === "Escape") {
			event.preventDefault();
			if (query) {
				holdStill();
				query = "";
			} else closeSearch();
		} else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
			event.preventDefault();
			if (cursorKey === null && cursor) cursorKey = threadKey(cursor);
			else move(event.key === "ArrowDown" ? 1 : -1);
			keyboardNav = true;
		} else if (event.key === "Enter" && cursor) {
			event.preventDefault();
			void preview(cursor);
		}
	}

	function move(step: 1 | -1) {
		if (!cursor) return;
		const next = ordered[ordered.indexOf(cursor) + step];
		if (!next) return;
		if (previewing) {
			void preview(next);
			return;
		}
		cursorKey = threadKey(next);
		scrollToCursor();
	}

	// Removed rows fade and collapse so the rest slide up into place.
	function rowOut(node: HTMLElement) {
		if (still || matchMedia("(prefers-reduced-motion: reduce)").matches) return { duration: 0 };
		node.style.pointerEvents = "none";
		node.dataset.leaving = "";
		const collapse = slide(node, { duration: 200, easing: cubicOut });
		return { ...collapse, css: (t: number, u: number) => `${collapse.css?.(t, u) ?? ""} opacity: ${t};` };
	}

	// Rows that arrive while the popup is open (new mail, undo) open up in place.
	// The first load, coming back from a preview and filtering stay instant.
	let settled = false;
	let still = false;
	function holdStill() {
		still = true;
		void tick().then(() => (still = false));
	}
	function rowIn(node: HTMLElement) {
		if (!settled || still || matchMedia("(prefers-reduced-motion: reduce)").matches) return { duration: 0 };
		// The cursor highlight aims for where rows settle once this one has opened.
		node.dataset.entering = String(node.offsetHeight);
		node.addEventListener("introend", () => delete node.dataset.entering, { once: true });
		const open = slide(node, { duration: 200, easing: cubicOut });
		return { ...open, css: (t: number, u: number) => `${open.css?.(t, u) ?? ""} opacity: ${t};` };
	}

	// One cursor highlight that glides between rows, like the app list's .cursor-highlight.
	let listElement = $state<HTMLElement | null>(null);
	let highlight = $state<{ top: number; height: number } | null>(null);
	// The cursor highlight is a keyboard affordance: it shows after a key and hides once the mouse moves.
	let keyboardNav = $state(false);
	let lastPointer: { x: number; y: number } | null = null;
	// Hover moves the cursor, as in the app list, so shortcuts act on the row under the pointer.
	let hovered: ThreadSummary | null = null;

	function onMousemove(event: MouseEvent) {
		// Chrome sends synthetic mousemoves when content scrolls under a still pointer.
		const moved = !lastPointer || lastPointer.x !== event.screenX || lastPointer.y !== event.screenY;
		lastPointer = { x: event.screenX, y: event.screenY };
		if (!moved) return;
		keyboardNav = false;
		if (hovered && ordered.includes(hovered)) cursorKey = threadKey(hovered);
	}

	$effect(() => {
		void cursor;
		void ordered;
		// Rows only render once loaded, which lands after the first fetch updates `ordered`.
		void loaded;
		void keyboardNav;
		if (!listElement) return;
		void tick().then(() => {
			const row = listElement?.querySelector<HTMLElement>("[data-cursor]:not([data-leaving])");
			if (!row || !listElement) {
				highlight = null;
				return;
			}
			// Aim for where the row settles once rows collapsing above it are gone.
			let collapsing = 0;
			for (const leaving of listElement.querySelectorAll<HTMLElement>("[data-leaving]")) {
				if (leaving.offsetTop < row.offsetTop) collapsing += leaving.offsetHeight;
			}
			for (const entering of listElement.querySelectorAll<HTMLElement>("[data-entering]")) {
				if (entering !== row && entering.offsetTop < row.offsetTop) collapsing -= Number(entering.dataset.entering) - entering.offsetHeight;
			}
			highlight = { top: row.offsetTop - collapsing, height: Number(row.dataset.entering ?? row.offsetHeight) };
		});
	});

	function scrollToCursor() {
		void tick().then(() => document.querySelector("[data-cursor]:not([data-leaving])")?.scrollIntoView({ block: "nearest" }));
	}

	function onKeydown(event: KeyboardEvent) {
		// The search field handles its own keys.
		if (event.target === searchInput) return;
		if (event.key === "Escape" && (previewing || selection.count > 0 || searching)) {
			event.preventDefault();
			if (previewing) closePreview();
			else if (selection.count > 0) selection.clear();
			else closeSearch();
			return;
		}
		const command = commandForKey(event, null);
		const find = (event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "f";
		if (find || command === "OpenSearch") {
			event.preventDefault();
			void openSearch();
			return;
		}
		if (command === "Undo") {
			event.preventDefault();
			void runUndo();
			return;
		}
		if (command === "CopyMessage") {
			if (!previewing || hasTextSelection()) return;
			event.preventDefault();
			void copier.copy(previewing);
			return;
		}
		if (!command || !cursor) return;
		const index = ordered.indexOf(cursor);
		const listOnly = !previewing;
		switch (command) {
			case "Down":
			case "Up":
				// The first press shows the cursor on the top row instead of skipping past it.
				if (cursorKey === null && !previewing) cursorKey = threadKey(cursor);
				else move(command === "Down" ? 1 : -1);
				break;
			case "Open":
				if (listOnly) void preview(cursor);
				break;
			case "ToggleSelect":
				if (listOnly) selection.toggle(threadKey(cursor), index);
				break;
			case "SelectRange":
				if (listOnly && selection.lastAnchor != null) selection.selectRange(selection.lastAnchor, index, ordered);
				break;
			case "ExtendDown":
			case "ExtendUp":
				if (listOnly) {
					const next = ordered[selection.extendKeyboard(command === "ExtendDown" ? 1 : -1, index, ordered)];
					if (next) cursorKey = threadKey(next);
					scrollToCursor();
				}
				break;
			case "SelectAll":
				if (listOnly) selection.selectAll(ordered);
				else selectEmailText();
				break;
			case "InvertSelection":
				if (listOnly) selection.invert(ordered);
				break;
			case "SelectSameSender":
				if (listOnly) selection.selectSameSender(senderKey(cursor), ordered, senderKey);
				break;
			case "Archive":
			case "Trash":
				act(command, true);
				break;
			case "MarkRead":
			case "MarkUnread":
				act(command, true);
				break;
			default:
				return;
		}
		keyboardNav = true;
		event.preventDefault();
	}

	async function signIn(email?: string) {
		await getUiPlatform().signIn?.(email);
		window.close();
	}

	async function open(options?: AppTabOptions) {
		await getUiPlatform().openAppTab(options);
		window.close();
	}

	onMount(() => {
		const loadSettings = () =>
			core.settings().then((settings) => {
				const parsed = parseSettings(settings);
				dark = parsed.theme === "dark";
				blockTrackers = parsed.block_trackers;
				document.documentElement.classList.toggle("dark", dark);
				localStorage.setItem("bolty.workspaceTheme", dark ? "dark" : "light");
			});
		void loadSettings().catch(() => undefined);
		void reload();
		return getUiPlatform().onCoreEvent((event) => {
			if (event.type === "SettingsChanged") void loadSettings().catch(() => undefined);
			if (event.type === "SyncStateChanged") onSyncState(event.state);
			if (event.type === "ThreadsChanged" || event.type === "AccountsChanged" || event.type === "NewMail") void reload();
		});
	});
</script>

<div class="app-root relative flex h-full w-full flex-col bg-bg font-sans">
	<header class="flex items-center gap-3 border-b border-line bg-panel px-4 py-3">
		{#if selected.length > 0 && !previewing}
			<button type="button" class={headerActionClass} use:tooltip={"Clear selection  Esc"} aria-label="Clear selection" onclick={() => selection.clear()}>
				<Icon name="close" size={17} />
			</button>
			<span class="min-w-0 flex-1 truncate text-[16px] font-medium text-ink">
				<span class="tabular-nums">{selected.length}</span> selected
			</span>
			<button type="button" class={headerActionClass} use:tooltip={"Archive  E"} aria-label="Archive selected" onclick={() => act("Archive")}>
				<Icon name="archive" size={18} />
			</button>
			<button type="button" class={headerActionClass} use:tooltip={"Delete  #"} aria-label="Delete selected" onclick={() => act("Trash")}>
				<Icon name="trash" size={18} />
			</button>
			<button type="button" class={headerActionClass} use:tooltip={"Mark as read  M"} aria-label="Mark selected as read" onclick={() => act("MarkRead")}>
				<Icon name="mailread" size={18} />
			</button>
			<button type="button" class={headerActionClass} use:tooltip={"Mark as unread  U"} aria-label="Mark selected as unread" onclick={() => act("MarkUnread")}>
				<Icon name="mailunread" size={18} />
			</button>
		{:else if searching && !previewing}
			<Icon name="search" size={18} class="shrink-0 text-ink-4" />
			<input
				bind:this={searchInput}
				bind:value={query}
				oninput={holdStill}
				onkeydown={onSearchKeydown}
				placeholder="Filter unread"
				spellcheck="false"
				aria-label="Filter unread mail"
				class="min-w-0 flex-1 bg-transparent text-[16px] text-ink outline-none placeholder:text-ink-4"
			/>
			<button type="button" class={["-mr-1.5", headerActionClass]} use:tooltip={"Close  Esc"} aria-label="Close filter" onclick={closeSearch}>
				<Icon name="close" size={17} />
			</button>
		{:else}
			<BoltySymbol alt="Bolty" class="h-[22px] shrink-0" />
			<span class="min-w-0 flex-1 truncate text-[16px] font-medium text-ink">
				Unread
				{#if loaded && accounts.length > 0}<span class="ml-1 tabular-nums text-ink-4">{countLabel}</span>{/if}
			</span>
		{/if}
		{#if previewing || (selected.length === 0 && !searching)}
			<div class="-mr-1.5 flex shrink-0 items-center gap-0.5">
				{#if !previewing}
					<button
						type="button"
						class={headerActionClass}
						use:tooltip={"Refresh"}
						aria-label="Refresh"
						aria-busy={refreshing}
						disabled={accounts.length === 0}
						onclick={forceRefresh}
					>
						<span class={["grid place-items-center", refreshing && "refresh-spin"]}><Icon name="refresh" size={18} /></span>
					</button>
					<button type="button" class={headerActionClass} use:tooltip={"Connect another account"} aria-label="Connect another account" onclick={() => void signIn()}>
						<Icon name="plus" size={18} />
					</button>
				{/if}
				<button type="button" class={headerActionClass} use:tooltip={"New message"} aria-label="New message" onclick={() => void open({ start: "compose" })}>
					<Icon name="compose" size={18} />
				</button>
				<button type="button" class={headerActionClass} use:tooltip={"Search"} aria-label="Search" onclick={() => void open({ start: "search" })}>
					<Icon name="search" size={18} />
				</button>
				<button
					type="button"
					class={headerActionClass}
					use:tooltip={previewing ? "Open in Bolty" : "Open Bolty"}
					aria-label={previewing ? "Open in Bolty" : "Open Bolty"}
					onclick={() => void open(previewing ? { thread: threadKey(previewing) } : undefined)}
				>
					<Icon name="external" size={18} />
				</button>
			</div>
		{/if}
	</header>

	{#if error}
		<p class="border-b border-line px-4 py-2.5 text-[13px] text-warn">{error}</p>
	{/if}

	{#if previewing}
		<PopupThreadPreview
			thread={previewing}
			detail={previewDetail}
			{dark}
			{blockTrackers}
			onback={closePreview}
			onarchive={() => act("Archive")}
			ontrash={() => act("Trash")}
			onunread={() => act("MarkUnread")}
		/>
	{:else}
		<div bind:this={listElement} class="relative min-h-0 flex-1 overflow-y-auto">
			{#if highlight && keyboardNav}
				<div
					class="cursor-highlight bg-bg-2"
					aria-hidden="true"
					style="transform:translateY({highlight.top}px); height:{highlight.height}px"
				></div>
			{/if}
			{#if !loaded}
				<!-- Empty until the first load; it's fast and a spinner would only flash. -->
			{:else if accounts.length === 0 && error}
				<div class="grid justify-items-center gap-4 px-4 py-12 text-center text-[14px] text-ink-3">
					Couldn’t load your mail.
					<button
						type="button"
						class="h-9 rounded-full border border-line px-4 text-[13px] font-medium text-ink-2 hover:bg-bg-2 hover:text-ink"
						onclick={() => void reload()}
					>
						Try again
					</button>
				</div>
			{:else if accounts.length === 0}
				<!-- Signed out: the backdrop below covers the popup. -->
			{:else}
				{#each groups as group (group.account.id)}
					{#if accounts.length > 1 || group.account.needs_sign_in}
						<div class="relative flex items-center gap-2 border-b border-line bg-bg-2 px-4 py-2.5 text-[13px] font-medium text-ink-2" in:rowIn|global>
							<span class="min-w-0 flex-1 truncate">{group.account.email}</span>
							{#if group.account.needs_sign_in}
								<button
									type="button"
									class="shrink-0 text-ink-3 hover:text-ink hover:underline"
									onclick={() => void removeAccount(group.account)}
								>
									Remove
								</button>
								<button type="button" class="shrink-0 text-warn hover:underline" onclick={() => void signIn(group.account.email)}>
									Sign in again
								</button>
							{:else}
								<span class="shrink-0 tabular-nums text-ink-4">{group.threads.filter((thread) => thread.unread).length}</span>
							{/if}
						</div>
					{/if}
					{#each group.threads as thread (threadKey(thread))}
						{@const current = cursor === thread}
						{@const checked = selection.has(threadKey(thread))}
						<div
							class={[
								"group relative flex cursor-pointer gap-3.5 border-b border-line px-4 py-3.5",
								checked ? "bg-accent-soft" : "hover:bg-bg-2",
							]}
							data-cursor={current || undefined}
							in:rowIn|global
							out:rowOut
							role="button"
							tabindex="0"
							onclick={(event) => clickRow(event, thread)}
							onmouseenter={() => {
								hovered = thread;
								if (!keyboardNav) cursorKey = threadKey(thread);
							}}
							onmouseleave={() => {
								if (hovered === thread) hovered = null;
							}}
							onkeydown={(event) => {
								if (event.key !== "Enter" || event.target !== event.currentTarget) return;
								event.stopPropagation();
								void preview(thread);
							}}
						>
							<button
								type="button"
								class="h-fit shrink-0 rounded-full pt-0.5"
								use:tooltip={checked ? "Deselect  X" : "Select  X"}
								aria-label={checked ? "Deselect" : "Select"}
								aria-pressed={checked}
								onclick={(event) => {
									event.stopPropagation();
									cursorKey = threadKey(thread);
									selection.toggle(threadKey(thread), ordered.indexOf(thread));
								}}
							>
								{#if checked}
									<span class="grid size-10 place-items-center rounded-full bg-accent text-white">
										<Icon name="check" size={18} />
									</span>
								{:else}
									<span class={["block", !thread.unread && "opacity-60"]}>
										<SenderAvatar
											name={thread.sender.full_name || "Unknown"}
											email={thread.sender.email}
											size={40}
										/>
									</span>
								{/if}
							</button>
							<div class="min-w-0 flex-1">
								<div class="flex items-baseline gap-2">
									<span
										class={[
											"min-w-0 flex-1 truncate text-[15px]",
											thread.unread ? "font-semibold text-ink" : "font-normal text-ink-3",
										]}
									>
										{thread.sender.full_name || "Unknown"}
									</span>
									<span class="shrink-0 text-[13px] font-medium tabular-nums text-ink-3 group-hover:invisible">
										{formatListDate(thread.last_message_at)}
									</span>
								</div>
								<p
									class={[
										"mt-0.5 truncate text-[14px]",
										thread.unread ? "font-medium text-ink" : "font-normal text-ink-3",
									]}
								>
									{thread.subject}
								</p>
								<p class={["mt-0.5 truncate text-[13.5px]", thread.unread ? "text-ink-3" : "text-ink-4"]}>
									{thread.snippet}
								</p>
							</div>
							<div class="absolute right-3 top-2.5 hidden items-center gap-1 group-hover:flex">
								<button
									type="button"
									class={rowActionClass}
									use:tooltip={"Archive  E"}
									aria-label="Archive"
									onclick={(event) => {
										event.stopPropagation();
										void apply([thread], "Archive");
									}}
								>
									<Icon name="archive" size={17} />
								</button>
								<button
									type="button"
									class={rowActionClass}
									use:tooltip={"Delete  #"}
									aria-label="Delete"
									onclick={(event) => {
										event.stopPropagation();
										void apply([thread], "Trash");
									}}
								>
									<Icon name="trash" size={17} />
								</button>
								<button
									type="button"
									class={rowActionClass}
									use:tooltip={thread.unread ? "Mark as read  M" : "Mark as unread  U"}
									aria-label={thread.unread ? "Mark as read" : "Mark as unread"}
									onclick={(event) => {
										event.stopPropagation();
										void apply([thread], thread.unread ? "MarkRead" : "MarkUnread");
									}}
								>
									<Icon name={thread.unread ? "mailread" : "mailunread"} size={17} />
								</button>
							</div>
						</div>
					{/each}
				{/each}
				{#if ordered.length === 0 && accounts.some((account) => !account.needs_sign_in)}
					<div class="px-4 py-12 text-center text-[14px] text-ink-3">{needle ? `No unread mail matches “${query.trim()}”.` : "No unread mail in your inbox."}</div>
				{/if}
			{/if}
		</div>
	{/if}
	<div class="pointer-events-none absolute inset-x-0 bottom-4 flex justify-center">
		<div class="pointer-events-auto"><ToastHost {undo} /></div>
	</div>
	{#if loaded && accounts.length === 0 && !error}
		<!-- Signed out, the popup opens on the sign-in screen's art (SignInScreen.svelte) instead of an empty list. -->
		<Backdrop class="absolute inset-0 z-20">
			<h1 class="mt-4 text-[20px] font-semibold tracking-[-0.3px] [text-shadow:0_1px_12px_rgb(0_0_0/0.45)]">Welcome to Bolty</h1>
			<p class="mt-2 max-w-[280px] text-[13.5px] leading-relaxed text-white/75 [text-shadow:0_1px_12px_rgb(0_0_0/0.45)]">
				Connect Gmail to see your unread mail here. Your mail stays on this device.
			</p>
			<button
				type="button"
				class="mt-6 min-w-[220px] rounded-full bg-white px-6 py-2.5 text-[14px] font-semibold text-[#232529] transition-transform duration-150 ease-out active:scale-[0.97]"
				onclick={() => void open({ auth: true })}
			>
				Continue with Google
			</button>
		</Backdrop>
	{/if}
</div>

<svelte:window onkeydown={onKeydown} onmousemove={onMousemove} />

<!-- Mounted on its own, outside BoltyApp, so it needs its own tooltip layer. -->
<TooltipHost />

<style>
	.cursor-highlight {
		position: absolute;
		top: 0;
		left: 0;
		width: 100%;
		transition:
			transform 180ms cubic-bezier(0.23, 1, 0.32, 1),
			height 180ms cubic-bezier(0.23, 1, 0.32, 1);
	}
	.refresh-spin {
		animation: refresh-spin 800ms linear infinite;
	}
	@keyframes refresh-spin {
		to {
			transform: rotate(360deg);
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.cursor-highlight {
			transition: none;
		}
		.refresh-spin {
			animation: none;
			opacity: 0.5;
		}
	}
</style>
