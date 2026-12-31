<!-- Thread list surface (mockup fd-list.jsx ListView): grouped scroll list + contact sidebar -->
<script lang="ts">
	import {
		Virtualizer,
		type VirtualItem,
		elementScroll,
		measureElement,
		observeElementOffset,
		observeElementRect,
	} from "@tanstack/virtual-core";
	import { onMount, untrack } from "svelte";
	import { cubicOut } from "svelte/easing";

	import type { Command, ThreadSummary } from "../core";
	import { startReaderScrollTracking } from "../performance";

	import {
		emptyStateCopy,
		filterVirtualItemsToRange,
		flattenThreadGroups,
		getWorkspaceContext,
		loadThreads,
		maybeLoadMoreOnScroll,
		threadKey,
		type SelectionState,
	} from "../workspace";

	import { viewLabel } from "../ui-spec";

	import EmptyState from "./EmptyState.svelte";
	import InboxLoading from "./InboxLoading.svelte";
	import DayGroupHeader from "./DayGroupHeader.svelte";
	import ThreadRow from "./ThreadRow.svelte";

	interface Props {
		selection: SelectionState;
		/** Keyboard cursor; defaults to workspace currentIndex. */
		cursorIndex?: number;
		/** Enter/open a thread (shell owns focus navigation). */
		onOpenThread?: (index: number) => void;
		/** Cursor moved via hover/click; defaults to writing ws.currentIndex. */
		onCursorChange?: (index: number) => void;
		/** A row's hover action (star, snooze, archive). */
		onAction?: (index: number, command: Command) => void;
	}

	let { selection, cursorIndex, onOpenThread, onCursorChange, onAction }: Props = $props();

	const ws = getWorkspaceContext();
	const empty = $derived(emptyStateCopy(ws.activeViewId, ws.search));

	const groups = $derived(ws.threadGroups);
	const ordered = $derived(ws.orderedThreads);
	// Clamp so there is always an active thread while the list is non-empty.
	const cursor = $derived(
		Math.max(0, Math.min(cursorIndex ?? ws.currentIndex, ordered.length - 1)),
	);
	const selecting = $derived(selection.count > 0);
	// Flat header+row list for the virtualizer, plus ordered-index -> item-index map.
	const flat = $derived(flattenThreadGroups(groups));

	function rowSelected(itemIndex: number) {
		const item = flat.items[itemIndex];
		return item?.kind === "row" && selection.has(threadKey(item.thread));
	}

	let scroller = $state<HTMLElement | null>(null);
	let virtualizer = $state<Virtualizer<HTMLElement, HTMLElement> | null>(null);
	// Push the windowed rows/height into state on every virtualizer change so the
	// rendered window tracks fast scrolls without a reactive-read indirection.
	let virtualItems = $state<VirtualItem[]>([]);
	const renderedVirtualItems = $derived(filterVirtualItemsToRange(virtualItems, flat.items.length));
	let totalSize = $state(0);

	function syncVirtual(v: Virtualizer<HTMLElement, HTMLElement>) {
		virtualItems = v.getVirtualItems();
		totalSize = v.getTotalSize();
	}

	function estimateSize(index: number) {
		return flat.items[index]?.kind === "header" ? 40 : 45;
	}

	function itemKey(index: number) {
		const item = flat.items[index];
		if (!item) return index;
		return item.kind === "header" ? `h:${item.key}` : item.key;
	}

	// Removed rows vanish at once so the next row slides into the cursor highlight without
	// the two overlapping (see `.rows-animating`); rows restored by undo fade back in.
	// Reloads, scroll windowing and view switches stay instant.
	function rowIn(_node: HTMLElement) {
		if (!ws.rowsAnimating) return { duration: 0 };
		return { duration: 200, easing: cubicOut, css: (t: number) => `opacity: ${t}` };
	}

	const cursorItem = $derived(
		renderedVirtualItems.find((vi) => {
			const item = flat.items[vi.index];
			return item?.kind === "row" && item.flatIndex === cursor;
		}),
	);

	function measureAction(node: HTMLElement) {
		virtualizer?.measureElement(node);
		return {
			destroy() {},
		};
	}
	// Only honour hover selection after a real pointer move — ignore the synthetic
	// mouseenter fired when rows scroll under a stationary cursor during keyboard nav.
	let mouseMoved = false;
	let cursorFromMouse = false;
	// The row the pointer last put the cursor on. The highlight snaps there and only glides
	// for keyboard moves, so hovering doesn't trail behind the mouse.
	let pointerCursor = $state(-1);
	const glide = $derived(cursor !== pointerCursor);

	function setCursor(index: number) {
		if (onCursorChange) {
			onCursorChange(index);
		} else {
			ws.currentIndex = index;
		}
	}

	function handleOpen(index: number) {
		pointerCursor = index;
		setCursor(index);
		onOpenThread?.(index);
	}

	function handleHover(index: number) {
		if (!mouseMoved) {
			return;
		}
		mouseMoved = false;
		cursorFromMouse = true;
		pointerCursor = index;
		setCursor(index);
	}

	function handleToggle(thread: ThreadSummary, index: number) {
		selection.toggle(threadKey(thread), index);
	}

	function handleRange(index: number) {
		const anchor = selection.lastAnchor ?? cursor;
		selection.selectRange(anchor, index, ordered);
	}

	onMount(() => {
		// The first event only records where the pointer is: Chrome fires a synthetic one when the list
		// mounts under a still pointer, which would otherwise pull the cursor off the thread just read.
		let last: { x: number; y: number } | null = null;
		const onMove = (event: MouseEvent) => {
			if (last && (last.x !== event.screenX || last.y !== event.screenY)) mouseMoved = true;
			last = { x: event.screenX, y: event.screenY };
		};
		window.addEventListener("mousemove", onMove);
		return () => window.removeEventListener("mousemove", onMove);
	});

	// Publish the scroller so loaders can prefetch/refresh against it.
	$effect(() => {
		ws.threadListScroller = scroller;
		return () => {
			if (ws.threadListScroller === scroller) {
				ws.threadListScroller = null;
			}
		};
	});

	$effect(() => {
		const element = scroller;
		if (!element) return;
		return startReaderScrollTracking({
			element,
			metricName: "list-scroll",
			accountId: () => ws.activeAccountId,
			context: () => ({
				activeViewId: ws.activeViewId,
				loadedThreadCount: ws.threads.length,
				renderedRowCount: renderedVirtualItems.length,
				totalVirtualSize: totalSize,
			}),
		});
	});

	// Build the virtualizer once the scroll element exists. The body is untracked so
	// this effect depends ONLY on `scroller` — the syncVirtual/_willUpdate calls below
	// invoke estimateSize/getVirtualItems which read `flat`, and tracking those would
	// recreate the virtualizer (and reset scroll) on every load-more append.
	$effect(() => {
		const el = scroller;
		if (!el) return;
		const cleanup = untrack(() => {
			const v = new Virtualizer<HTMLElement, HTMLElement>({
				count: flat.items.length,
				getScrollElement: () => el,
				estimateSize,
				getItemKey: itemKey,
				// Generous buffer so a fast fling doesn't outrun the rendered window.
				overscan: 20,
				measureElement,
				scrollToFn: elementScroll,
				observeElementRect,
				observeElementOffset,
				onChange: () => syncVirtual(v),
			});
			virtualizer = v;
			const dispose = v._didMount();
			// One-time: wires the scroll-offset observers. Never call again — a second
			// _willUpdate re-subscribes and yanks scroll to offset 0.
			v._willUpdate();
			syncVirtual(v);
			return dispose;
		});
		return () => {
			cleanup?.();
			virtualizer = null;
		};
	});

	// Keep item count current as threads load/append. setOptions + re-read only; the
	// getVirtualItems memo already includes count, so no _willUpdate (see above).
	// Pre-DOM so rows never render against a stale window: keys and positions must
	// change in the same frame for the exit/restore animation to target the right row.
	$effect.pre(() => {
		const count = flat.items.length;
		const v = virtualizer;
		if (!v) return;
		v.setOptions({ ...v.options, count });
		syncVirtual(v);
	});

	// Keep the keyboard cursor visible; skip when the move came from the pointer.
	// align "auto" leaves an already-visible row untouched (old scroll-only-if-offscreen).
	// Only react to cursor moves: `flat` is read untracked and the last-cursor guard
	// stops a load-more append from re-running this and yanking scroll to the cursor.
	let lastScrolledCursor = -1;
	$effect(() => {
		const index = cursor;
		if (cursorFromMouse) {
			cursorFromMouse = false;
			lastScrolledCursor = index;
			return;
		}
		if (index === lastScrolledCursor) return;
		lastScrolledCursor = index;
		const v = virtualizer;
		if (!v) return;
		const itemIndex = untrack(() => flat.rowToItem[index]);
		if (itemIndex == null) return;
		v.scrollToIndex(itemIndex, { align: "auto" });
	});
</script>

<div class="flex min-h-0 flex-1 flex-col">
	<div class="flex min-w-0 flex-1 flex-col overflow-hidden">
		{#if ordered.length === 0 && ws.threadListLoadingInitial}
			<!-- List not settled yet (first load in flight / stale cache freshening), so "All clear." never flashes before data arrives. -->
			<!-- Searches answer fast, so they show nothing while running. -->
			<div class="relative flex-1">
				{#if !ws.search}<InboxLoading label={`Loading ${viewLabel(ws.activeViewId)}`} contained />{/if}
			</div>
		{:else if ordered.length === 0 && ws.threadListError}
			<EmptyState
				title="Couldn’t load mail"
				body={ws.threadListError}
				action={{ label: "Try again", run: () => void loadThreads(ws, { resetVisual: true }) }}
			/>
		{:else if ordered.length === 0}
			<EmptyState title={empty.title} body={empty.body} />
		{:else}
			<div
				bind:this={scroller}
				class="flex-1 overflow-y-auto pt-1 pb-6"
				onscroll={() => maybeLoadMoreOnScroll(ws)}
			>
				<div
					class:rows-animating={ws.rowsAnimating}
					style="position:relative; width:100%; height:{totalSize}px"
				>
					{#if cursorItem}
						<div
							class="cursor-highlight bg-bg-2"
							class:glide
							aria-hidden="true"
							style="transform:translateY({cursorItem.start}px); height:{cursorItem.size}px"
						></div>
					{/if}
					{#each renderedVirtualItems as vi (itemKey(vi.index))}
						{@const item = flat.items[vi.index]}
						<div
							data-index={vi.index}
							use:measureAction
							in:rowIn
							style="position:absolute; top:0; left:0; width:100%; transform:translateY({vi.start}px)"
						>
							{#if item.kind === "header"}
								<DayGroupHeader label={item.label} count={item.count} />
							{:else}
								<ThreadRow
									thread={item.thread}
									index={item.flatIndex}
									selected={selection.has(threadKey(item.thread))}
									selectedAbove={rowSelected(vi.index - 1)}
									selectedBelow={rowSelected(vi.index + 1)}
									cursor={item.flatIndex === cursor}
									{selecting}
									showAvatar={ws.settings.sender_avatars}
									onopen={handleOpen}
									ontoggle={handleToggle}
									onrange={handleRange}
									onhover={handleHover}
									onaction={(index, command) => {
										setCursor(index);
										onAction?.(index, command);
									}}
								/>
							{/if}
						</div>
					{/each}
				</div>
				{#if ws.threadListLoadingMore}
					<div class="px-[22px] py-4 font-mono text-[11px] text-ink-4">Loading more…</div>
				{/if}
			</div>
		{/if}
	</div>
</div>

<style>
	/* Inset like ThreadRow's selection block, wrapping the gutter checkbox. */
	.cursor-highlight {
		position: absolute;
		top: 0;
		left: calc(clamp(12px, 3vw, 72px) - 12px);
		right: calc(clamp(32px, 7vw, 120px) - 12px);
		border-radius: 10px;
	}
	.cursor-highlight.glide {
		transition:
			transform 180ms cubic-bezier(0.23, 1, 0.32, 1),
			height 180ms cubic-bezier(0.23, 1, 0.32, 1);
	}
	.rows-animating > div:not(.cursor-highlight) {
		transition: transform 200ms cubic-bezier(0.23, 1, 0.32, 1);
	}
	@media (prefers-reduced-motion: reduce) {
		.rows-animating > div:not(.cursor-highlight),
		.cursor-highlight {
			transition: none;
		}
	}
</style>
