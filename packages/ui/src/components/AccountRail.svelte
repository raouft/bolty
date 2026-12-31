<!-- Slim left rail of the full app: one-click account switching and Settings (macOS: AccountRail.swift) -->
<script lang="ts">
	import { onDestroy, untrack } from "svelte";

	import {
		connectAccount,
		disconnectAccount,
		getWorkspaceContext,
		goHome,
		IDLE_DRAG,
		dragOffset,
		draggedOrder,
		isRailItemActive,
		openSettings,
		railAccounts,
		railBadge,
		railDragReduce,
		railFilterAfterClick,
		railItems,
		reorderAccounts,
		setAccountFilter,
		type RailDrag,
		type RailDragEvent,
		type RailItem,
	} from "../workspace";

	import AccountAvatar from "./AccountAvatar.svelte";
	import BoltySymbol from "./BoltySymbol.svelte";
	import Dropdown from "./Dropdown.svelte";
	import Icon from "./Icon.svelte";
	import RailTile from "./RailTile.svelte";

	const ws = getWorkspaceContext();

	const totalUnread = $derived(ws.accounts.reduce((sum, account) => sum + account.unread_count, 0));

	const SLIDE_MS = 150;
	// Holding ⌘ alone this long shows each tile's ⌘-digit shortcut, like Slack.
	const HINT_DELAY_MS = 400;

	let commandHeld = $state(false);
	$effect(() => {
		let timer: ReturnType<typeof setTimeout> | undefined;
		const hide = () => {
			clearTimeout(timer);
			timer = undefined;
			commandHeld = false;
		};
		const down = (e: KeyboardEvent) => {
			const alone = (e.key === "Meta" || e.key === "Control") && !e.shiftKey && !e.altKey;
			if (!alone) return hide();
			if (!timer && !commandHeld) timer = setTimeout(() => (commandHeld = true), HINT_DELAY_MS);
		};
		const up = (e: KeyboardEvent) => {
			if (e.key === "Meta" || e.key === "Control") hide();
		};
		window.addEventListener("keydown", down, true);
		window.addEventListener("keyup", up, true);
		window.addEventListener("blur", hide);
		return () => {
			hide();
			window.removeEventListener("keydown", down, true);
			window.removeEventListener("keyup", up, true);
			window.removeEventListener("blur", hide);
		};
	});

	let drag = $state<RailDrag>(IDLE_DRAG);
	const showShortcuts = $derived(commandHeld && drag.phase === "idle");
	const shown = $derived(railAccounts(drag, ws.accounts));
	const items = $derived(railItems(shown));
	// A drag ends in a click on the tile under the pointer; that click is not a selection.
	let swallowClick = false;
	let stopListening: (() => void) | null = null;
	let settleTimer: ReturnType<typeof setTimeout> | undefined;

	// Reads through a call so TypeScript doesn't narrow `drag` across dispatches.
	const phase = () => drag.phase;

	function dispatch(event: RailDragEvent) {
		const before = drag;
		drag = railDragReduce(drag, event);
		if (before.phase === "dragging" && drag.phase === "committing") commitDrag();
		else if (drag.phase === "idle" && before.phase !== "idle") swallowClick = false;
		if (drag.phase === "idle") stopListening?.();
	}

	function commitDrag() {
		swallowClick = true;
		setTimeout(() => (swallowClick = false), 0);
		const order = draggedOrder(drag);
		if (order) void reorderAccounts(ws, order);
		const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
		settleTimer = setTimeout(() => dispatch({ type: "settle" }), reduced ? 0 : SLIDE_MS);
	}

	$effect(() => {
		const ids = ws.accounts.map((account) => account.id);
		untrack(() => dispatch({ type: "accountsChanged", ids }));
	});

	function pressTile(event: PointerEvent, id: string) {
		if (event.button !== 0 || event.ctrlKey || phase() !== "idle") return;
		swallowClick = false;
		dispatch({ type: "press", id, ids: ws.accounts.map((account) => account.id), y: event.clientY });
		if (phase() !== "pressed") return;
		const tile = event.currentTarget as HTMLElement;
		const pointerId = event.pointerId;
		const move = (e: PointerEvent) => {
			const before = phase();
			dispatch({ type: "move", y: e.clientY });
			if (before === "pressed" && phase() === "dragging") {
				ws.openMenu = null;
				swallowClick = true;
				try {
					tile.setPointerCapture(pointerId);
				} catch {}
			}
		};
		const up = () => dispatch({ type: "release" });
		const cancel = () => {
			try {
				tile.releasePointerCapture(pointerId);
			} catch {}
			dispatch({ type: "cancel" });
		};
		const key = (e: KeyboardEvent) => {
			if (e.key !== "Escape" || phase() !== "dragging") return;
			e.preventDefault();
			e.stopPropagation();
			cancel();
			// The button is still held: the click its release produces must not select the tile.
			swallowClick = true;
			window.addEventListener("pointerup", () => setTimeout(() => (swallowClick = false), 0), { once: true });
		};
		window.addEventListener("pointermove", move);
		window.addEventListener("pointerup", up);
		window.addEventListener("pointercancel", cancel);
		window.addEventListener("keydown", key, true);
		stopListening = () => {
			window.removeEventListener("pointermove", move);
			window.removeEventListener("pointerup", up);
			window.removeEventListener("pointercancel", cancel);
			window.removeEventListener("keydown", key, true);
			stopListening = null;
		};
	}

	onDestroy(() => {
		stopListening?.();
		clearTimeout(settleTimer);
	});

	function tileStyle(index: number): string | undefined {
		const offset = dragOffset(drag, index);
		const lifted = drag.phase === "dragging" || drag.phase === "committing" ? drag.from === index : false;
		if (offset === 0 && !lifted) return undefined;
		return `transform: translateY(${offset}px)${lifted ? " scale(1.04)" : ""}`;
	}

	function select(item: RailItem, event: MouseEvent) {
		if (swallowClick) {
			swallowClick = false;
			return;
		}
		ws.openMenu = null;
		if (item.kind === "account" && item.account.needs_sign_in) {
			if (!ws.accountConnectInFlight) void connectAccount(ws, item.account.email);
			return;
		}
		const next = railFilterAfterClick(item, ws.accounts, ws.filteredAccountIds, event.metaKey || event.ctrlKey);
		void setAccountFilter(ws, next);
	}

	function openAccountMenu(event: MouseEvent, id: string) {
		event.preventDefault();
		ws.openMenu = `rail:${id}`;
	}

	const menuItemClass =
		"flex w-full items-center rounded-[7px] px-2.5 py-2 text-left text-[13px] font-[450] text-ink-2 hover:bg-bg-3 hover:text-ink";

	function closeMenuThen(action: () => Promise<unknown> | void) {
		ws.openMenu = null;
		void action();
	}

</script>

<!-- z-[70]: its menus must stack above search suggestions (z-60), like Shell.swift's zIndex(10). -->
<nav aria-label="Accounts" class="relative z-[70] flex w-14 shrink-0 flex-col bg-bg font-sans">
	<!-- The divider starts below this cell so it never runs beside the window controls. -->
	<div class="grid h-[52px] shrink-0 place-items-center border-b border-line">
		<button type="button" onclick={() => void goHome(ws)} aria-label="Bolty inbox" class="flex items-center">
			<BoltySymbol class="h-[17px] opacity-60" />
		</button>
	</div>

	<div class="flex min-h-0 flex-1 flex-col items-center border-r border-line">
		<div class="flex flex-col items-center gap-3 pt-3">
			{#each items as item (item.kind === "all" ? "all" : item.account.id)}
				{#if item.kind === "all"}
					<RailTile
						active={isRailItemActive(item, ws.accounts, ws.filteredAccountIds)}
						hint="All accounts  ⌘1"
						label="All accounts"
						badge={railBadge(totalUnread)}
						avatar
						shortcut={showShortcuts ? "⌘1" : null}
						onclick={(event) => select(item, event)}
					>
						<span class="grid size-8 place-items-center rounded-[8px] bg-bg-3 text-ink-2">
							<Icon name="allaccounts" size={16} />
						</span>
					</RailTile>
				{:else}
					{@const account = item.account}
					{@const index = shown.indexOf(account)}
					{@const lifted = (drag.phase === "dragging" || drag.phase === "committing") && drag.from === index}
					<div
						role="presentation"
						onpointerdown={(event) => pressTile(event, account.id)}
						style={tileStyle(index)}
						class={[
							"relative touch-none select-none",
							drag.phase === "dragging" && !lifted && "transition-transform duration-150 ease-out motion-reduce:transition-none",
							drag.phase === "committing" && "transition-transform duration-150 ease-out motion-reduce:transition-none",
							lifted && "z-10 rounded-[8px] shadow-[0_6px_16px_rgb(0_0_0/0.35)]",
							lifted && drag.phase === "dragging" && "!transition-none",
						]}
					>
						<RailTile
							active={isRailItemActive(item, ws.accounts, ws.filteredAccountIds)}
							hint={account.needs_sign_in ? `${account.email} was signed out. Click to sign in again.` : `${account.email}  ⌘${index + 2}`}
							label={account.needs_sign_in ? `${account.email} was signed out. Sign in again` : account.email}
							badge={railBadge(account.unread_count)}
							warning={account.needs_sign_in}
							avatar
							{lifted}
							shortcut={showShortcuts && index < 8 ? `⌘${index + 2}` : null}
							onclick={(event) => select(item, event)}
							oncontextmenu={(event) => openAccountMenu(event, account.id)}
						>
							<AccountAvatar square label={account.display_name || account.email} avatarUrl={account.avatar_url} class="size-8 text-[13px]" />
						</RailTile>
						<Dropdown id={`rail:${account.id}`} align="left" width={200}>
							{#if account.needs_sign_in}
								<button
									type="button"
									role="menuitem"
									onclick={() => closeMenuThen(() => connectAccount(ws, account.email))}
									class={menuItemClass}
								>
									Sign in again
								</button>
							{/if}
							<button
								type="button"
								role="menuitem"
								onclick={() => closeMenuThen(() => disconnectAccount(ws, account.id))}
								class={menuItemClass}
							>
								{account.needs_sign_in ? "Remove" : "Sign out"}
							</button>
						</Dropdown>
					</div>
				{/if}
			{/each}
			<RailTile
				active={false}
				hint="Connect another account"
				label="Connect another account"
				onclick={() => {
					ws.openMenu = null;
					void connectAccount(ws);
				}}
			>
				<Icon name="plus" size={14} class="text-ink-3" />
			</RailTile>
		</div>

		<div class="mt-auto pb-3">
			<RailTile
				active={false}
				hint="Settings  ⌘,"
				label="Settings"
				onclick={() => openSettings(ws)}
			>
				<Icon name="settings" size={16} />
			</RailTile>
		</div>
	</div>
</nav>
