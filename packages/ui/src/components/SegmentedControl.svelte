<!-- Pick-one control (macOS: SegmentedControl in Features/Settings/SettingsView.swift). Arrow keys move and select. -->
<script lang="ts" generics="T extends string">
	interface Props {
		options: readonly { value: T; label: string }[];
		value: T;
		label: string;
		onchange: (value: T) => void;
	}

	let { options, value, label, onchange }: Props = $props();

	function onkeydown(event: KeyboardEvent & { currentTarget: HTMLButtonElement }, index: number) {
		const step = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
		if (!step) return;
		event.preventDefault();
		const next = (index + step + options.length) % options.length;
		onchange(options[next]!.value);
		(event.currentTarget.parentElement?.children[next] as HTMLElement | undefined)?.focus();
	}
</script>

<div role="radiogroup" aria-label={label} class="flex shrink-0 gap-0.5 rounded-[8px] bg-bg-3 p-0.5">
	{#each options as option, index (option.value)}
		{@const selected = option.value === value}
		<button
			type="button"
			role="radio"
			aria-checked={selected}
			tabindex={selected ? 0 : -1}
			onclick={() => onchange(option.value)}
			onkeydown={(event) => onkeydown(event, index)}
			class={[
				"h-7 min-w-[52px] rounded-[6px] px-3 text-[13px] font-[450] outline-none focus-visible:ring-2 focus-visible:ring-accent",
				selected ? "bg-panel text-ink shadow-sm" : "text-ink-3 hover:text-ink",
			]}
		>
			{option.label}
		</button>
	{/each}
</div>
