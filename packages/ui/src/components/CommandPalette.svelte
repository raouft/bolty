<!-- Command palette — ported from fd-overlays.jsx Palette (props-driven, no global listeners) -->
<script lang="ts">
	import { tick } from "svelte";

	import type { Command } from "../core";
	import type { IconName } from "../icons";
	import { settle } from "../motion";

	import Icon from "./Icon.svelte";

	export interface PaletteAction {
		/** Shared command to run; entries without one (accounts, search, threads) are handled by id. */
		command?: Command;
		id: string;
		label: string;
		group: string;
		keywords?: string;
		detail?: string;
		shortcut?: string[];
		/** Shows a checkmark (labels already on the thread). */
		checked?: boolean;
	}

	interface Props {
		actions: PaletteAction[];
		onrun: (action: PaletteAction) => void;
		onclose: () => void;
		onquery?: (query: string) => Promise<PaletteAction[]>;
		placeholder?: string;
		/** Heading above the field, for pickers opened from a command. */
		title?: { icon: IconName; text: string };
		hints?: string[];
		query?: string;
	}

	let {
		actions,
		onrun,
		onclose,
		onquery,
		placeholder = "Type a command, jump to a thread, or search…",
		title,
		hints = ["↑↓ choose", "↵ run", "commands, senders, subjects"],
		query = $bindable(""),
	}: Props = $props();

	const ENTER = 200;
	const LEAVE = 120;

	let idx = $state(0);
	let listEl = $state<HTMLElement>();
	/** Fading out: still mounted, but no longer takes keys. */
	let leaving = false;
	let inputEl = $state<HTMLInputElement>();
	let remoteActions = $state<PaletteAction[]>([]);
	let searching = $state(false);

	const filtered = $derived.by(() => {
		const q = query.trim().toLowerCase();
		if (!q) return actions;
		const matches = actions.filter((a) => `${a.label} ${a.keywords ?? ""} ${a.group}`.toLowerCase().includes(q));
		// Within each group, a row whose name matches comes before one that only matches by keyword.
		const named = (a: PaletteAction) => a.label.toLowerCase().includes(q);
		const ordered = [...new Set(matches.map((a) => a.group))].flatMap((group) => {
			const rows = matches.filter((a) => a.group === group);
			return [...rows.filter(named), ...rows.filter((a) => !named(a))];
		});
		return [...ordered, ...remoteActions];
	});

	// Preserve group order by first appearance.
	const groups = $derived.by(() => {
		const map = new Map<string, PaletteAction[]>();
		for (const action of filtered) {
			const bucket = map.get(action.group);
			if (bucket) bucket.push(action);
			else map.set(action.group, [action]);
		}
		return [...map.entries()];
	});

	// Keep the highlighted row valid as the filter narrows.
	$effect(() => {
		if (idx > filtered.length - 1) idx = 0;
	});

	$effect(() => {
		inputEl?.focus();
	});

	$effect(() => {
		const value = query.trim();
		idx = 0;
		listEl?.scrollTo({ top: 0 });
		remoteActions = [];
		searching = false;
		if (!onquery || value.length < 2) return;
		searching = true;
		const timer = setTimeout(() => {
			void onquery(value)
				.then((results) => {
					if (query.trim() === value) remoteActions = results;
				})
				.catch(() => {
					if (query.trim() === value) remoteActions = [];
				})
				.finally(() => {
					if (query.trim() === value) searching = false;
				});
		}, 120);
		return () => clearTimeout(timer);
	});

	/** Opened again before it finished leaving: starts over, like a fresh one. */
	function reopened() {
		if (!leaving) return;
		leaving = false;
		query = "";
		idx = 0;
		inputEl?.focus();
	}

	/** Only the arrow keys scroll; pointing at a half-hidden row must not move it. */
	function move(to: number) {
		idx = Math.max(0, Math.min(filtered.length - 1, to));
		void tick().then(() => {
			// The first row brings its heading along.
			if (idx === 0) listEl?.scrollTo({ top: 0 });
			else listEl?.querySelector("[data-active]")?.scrollIntoView({ block: "nearest" });
		});
	}

	function close() {
		leaving = true;
		onclose();
	}

	function pick(action: PaletteAction) {
		onrun(action);
		close();
	}

	function onkeydown(event: KeyboardEvent) {
		if (leaving) return;
		if (event.key === "Escape") {
			close();
		} else if (event.key === "ArrowDown") {
			event.preventDefault();
			move(idx + 1);
		} else if (event.key === "ArrowUp") {
			event.preventDefault();
			move(idx - 1);
		} else if (event.key === "Enter") {
			event.preventDefault();
			const action = filtered[idx];
			if (action) pick(action);
		}
	}
</script>

<div
	class="fixed inset-0 z-[200] grid pt-[14vh]"
	style="background: oklch(0.1 0.01 260 / 0.45); place-items: flex-start center;"
	transition:settle={{ from: 1, enter: ENTER, leave: LEAVE }}
	onoutrostart={() => (leaving = true)}
	onintrostart={reopened}
	onclick={close}
	role="presentation"
>
	<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
	<div
		class="w-[min(680px,calc(100vw-32px))] origin-top overflow-hidden rounded-[16px] border border-white/10 bg-[#2a2d32] font-sans text-[#f4f4f2]"
		style="box-shadow: 0 24px 70px oklch(0.08 0.01 260 / 0.55);"
		transition:settle={{ from: 0.96, enter: ENTER, leave: LEAVE }}
		onclick={(event) => event.stopPropagation()}
	>
		{#if title}
			<div class="flex items-center gap-2.5 px-[22px] pt-[18px] text-[14px] text-white/55">
				<Icon name={title.icon} size={16} />
				<span>{title.text}</span>
			</div>
		{/if}
		<!-- svelte-ignore a11y_autofocus -->
		<input
			bind:this={inputEl}
			bind:value={query}
			{onkeydown}
			{placeholder}
			class="w-full border-b border-white/[0.08] bg-transparent px-[22px] py-[18px] text-[18px] text-[#f4f4f2] outline-none placeholder:text-white/40"
			autofocus
		/>
		<div bind:this={listEl} class="max-h-[min(440px,58vh)] scroll-py-2 overflow-y-auto px-2 pb-2 [scrollbar-width:none]">
			{#each groups as [group, items] (group)}
				<div class={group ? "" : "pt-2"}>
					{#if group}
						<div class="truncate px-3.5 pt-4 pb-1.5 text-[13px] font-medium text-white/45">{group}</div>
					{/if}
					{#each items as action (action.id)}
						{@const active = filtered.indexOf(action) === idx}
						<button
							type="button"
							tabindex="-1"
							onpointermove={() => (idx = filtered.indexOf(action))}
							data-active={active || undefined}
							onclick={() => pick(action)}
							class={[
								"flex min-h-10 w-full items-center gap-3 rounded-[10px] px-3.5 py-2 text-left",
								active ? "bg-white/[0.09]" : "bg-transparent",
							]}
						>
							<span class="flex min-w-0 flex-1 items-baseline gap-3">
								<span class={["truncate text-[16px] font-medium text-[#f4f4f2]", action.detail ? "max-w-[60%] shrink-0" : "min-w-0"]}
									>{action.label}</span
								>
								{#if action.detail}<span class="min-w-0 flex-1 truncate text-[14px] text-white/45">{action.detail}</span>{/if}
							</span>
							{#if action.checked}
								<Icon name="check" size={16} class="shrink-0 text-[#f4f4f2]" />
							{/if}
							{#if action.shortcut}
								<span class="flex shrink-0 gap-1">
									{#each action.shortcut as key, i (i)}
										<kbd
											class="grid h-[22px] min-w-[22px] place-items-center rounded-[6px] bg-white/[0.07] px-1.5 font-sans text-[13px] font-medium uppercase text-white/60"
											>{key}</kbd
										>
									{/each}
								</span>
							{/if}
						</button>
					{/each}
				</div>
			{/each}
			{#if filtered.length === 0}
				<div class="p-6 text-center text-[14px] text-white/45">{searching ? "Searching…" : "No matches"}</div>
			{/if}
		</div>
		<div class="flex gap-[18px] overflow-hidden border-t border-white/[0.08] px-[22px] py-3 text-[13px] whitespace-nowrap text-white/45">
			{#each hints as hint (hint)}<span>{hint}</span>{/each}
		</div>
	</div>
</div>
