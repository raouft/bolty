<!-- Picks when to send the draft, when to be reminded, or when a conversation comes back: a typed time ("8 am", "3 days"), a
     preset, or a custom date (macOS: WhenDialog in Overlays.swift). -->
<script lang="ts">
	import { formatWake } from "../workspace";
	import { core, type SnoozeKind, type SnoozeOption } from "../core";

	import DateTimePicker from "./DateTimePicker.svelte";
	import Modal from "./Modal.svelte";
	import Icon from "./Icon.svelte";

	interface Props {
		purpose: "send-later" | "remind" | "snooze";
		/** Fires with the chosen time (ms); `kind` is for snoozing. */
		onpick: (at: number, kind: SnoozeKind) => void;
		onclose: () => void;
	}

	let { purpose, onpick, onclose }: Props = $props();

	const TITLES = { "send-later": "Send later", remind: "Remind me if no reply", snooze: "Remind me later" };
	const icon = $derived(purpose === "remind" ? "alarm" : "clock");

	let kind = $state<SnoozeKind>("snooze");
	const KINDS: { id: SnoozeKind; label: string }[] = [
		{ id: "snooze", label: "Snooze" },
		{ id: "follow-up", label: "Follow up" },
	];
	let input = $state<HTMLInputElement>();

	let presets = $state<SnoozeOption[]>([]);
	void core.snoozeOptions().then((options) => (presets = options));

	let typed = $state("");
	/** What the core read, and the text it read it from. */
	let parsed = $state<{ text: string; at: number | undefined } | null>(null);
	let active = $state(0);

	$effect(() => {
		const text = typed.trim();
		if (!text) return;
		void core.parseWhen(text).then((at) => {
			if (typed.trim() === text) parsed = { text, at };
		});
	});

	// Typing replaces the presets with what it reads as, once read; an older reading never shows.
	const reading = $derived(parsed?.text === typed.trim() ? parsed : null);
	const rows = $derived(
		!typed.trim()
			? presets
			: reading?.at
				? [{ id: "typed", label: reading.text, wake_at: reading.at }]
				: [],
	);
	$effect(() => {
		void rows.length;
		active = 0;
	});

	let custom = $state(Date.now() + 3_600_000);
	let customOpen = $state(false);

	const formatCustom = (at: number) =>
		new Date(at).toLocaleString([], { weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });


	function choose(at: number) {
		onpick(at, kind);
		onclose();
	}

	function keydown(event: KeyboardEvent) {
		if (event.key === "ArrowDown" || event.key === "ArrowUp") {
			event.preventDefault();
			if (rows.length) active = (active + (event.key === "ArrowDown" ? 1 : -1) + rows.length) % rows.length;
		} else if (event.key === "Enter") {
			event.preventDefault();
			if (rows[active]) choose(rows[active].wake_at);
		}
	}
</script>

{#snippet kinds()}
	<div class="flex gap-0.5 rounded-[7px] bg-bg-2 p-0.5">
		{#each KINDS as option (option.id)}
			<button
				type="button"
				aria-pressed={kind === option.id}
				onclick={() => {
					kind = option.id;
					input?.focus();
				}}
				class={[
					"rounded-[5px] px-2.5 py-1 text-[11px] font-medium",
					kind === option.id ? "bg-panel text-ink shadow-sm" : "text-ink-3",
				]}
			>
				{option.label}
			</button>
		{/each}
	</div>
{/snippet}

<Modal {icon} title={TITLES[purpose]} header={purpose === "snooze" ? kinds : undefined} {onclose}>
	<div class="border-b border-line px-[18px] py-3">
		<!-- svelte-ignore a11y_autofocus -->
		<input
			bind:this={input}
			bind:value={typed}
			onkeydown={keydown}
			autofocus
			placeholder="Try: 8 am, 3 days, aug 7"
			aria-label="When"
			class="w-full border-none bg-transparent text-[15px] text-ink outline-none placeholder:text-ink-4"
		/>
	</div>

	<div class="p-1.5">
		{#each rows as row, i (row.id)}
			<button
				type="button"
				onclick={() => choose(row.wake_at)}
				onmouseenter={() => (active = i)}
				class={["flex w-full items-center gap-3 rounded-[7px] px-3 py-2.5 text-left", i === active && "bg-bg-2"]}
			>
				<span class="grid w-5 place-items-center text-ink-3">
					<Icon name={icon} size={14} />
				</span>
				<span class="flex-1 truncate text-[13px] font-medium text-ink">{row.label}</span>
				<span class="font-mono text-[11.5px] text-ink-3">{formatWake(row.wake_at)}</span>
			</button>
		{:else}
			{#if reading}<p class="px-3 py-2.5 text-[13px] text-ink-4">Can’t read that as a time</p>{/if}
		{/each}
	</div>

	<div class="border-t border-line px-[18px] py-3">
		<div class="flex items-center gap-2">
			<button
				type="button"
				onclick={() => (customOpen = !customOpen)}
				aria-expanded={customOpen}
				class="-ml-2 flex flex-1 items-center gap-2 rounded-[6px] px-2 py-1.5 text-left outline-none hover:bg-bg-2"
			>
				<span class="text-[11px] font-medium uppercase tracking-[0.6px] text-ink-4">Custom</span>
				<span class="flex-1 text-[12px] text-ink">{formatCustom(custom)}</span>
				<Icon name="chevron" size={12} class={`text-ink-4 transition-transform ${customOpen ? "rotate-90" : ""}`} />
			</button>
			<button
				type="button"
				onclick={() => custom > Date.now() && choose(custom)}
				disabled={custom <= Date.now()}
				class="rounded-[6px] bg-accent px-3 py-1.5 text-[12px] font-medium text-white disabled:opacity-40"
			>
				{purpose === "send-later" ? "Schedule" : "Set"}
			</button>
		</div>
		{#if customOpen}
			<div class="pt-3">
				<DateTimePicker value={custom} onchange={(next) => (custom = next)} />
			</div>
		{/if}
		{#if custom <= Date.now()}
			<p class="mt-1.5 text-[11px] text-warn">Pick a future date and time.</p>
		{/if}
	</div>
</Modal>
