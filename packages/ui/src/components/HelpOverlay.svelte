<!-- Keyboard shortcut cheat-sheet (macOS: Overlays.swift HelpOverlay) -->
<script lang="ts">
	import KeyCap from "./KeyCap.svelte";

	export interface HelpRow {
		label: string;
		keys: string[][];
	}

	export interface HelpSection {
		head: string;
		column: number;
		rows: HelpRow[];
	}

	interface Props {
		shortcuts: HelpSection[];
		onclose: () => void;
	}

	let { shortcuts, onclose }: Props = $props();

	const columns = $derived(
		Array.from({ length: Math.max(0, ...shortcuts.map((section) => section.column)) + 1 }, (_, column) =>
			shortcuts.filter((section) => section.column === column),
		),
	);
</script>

<div
	class="fixed inset-0 z-[300] grid place-items-center"
	style="background: oklch(0.22 0.008 60 / 0.45); animation: fadein 180ms ease;"
	onclick={onclose}
	role="presentation"
>
	<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
	<div
		class="w-[920px] max-w-[92vw] rounded-[14px] border border-line bg-panel px-8 pt-6 pb-7 font-sans"
		style="box-shadow: 0 24px 60px oklch(0.2 0.01 60 / 0.25);"
		onclick={(event) => event.stopPropagation()}
	>
		<div class="mb-6 flex items-center justify-between border-b border-line pb-4">
			<span class="text-[15px] font-semibold text-ink">Shortcuts</span>
			<span class="flex items-center gap-1.5 text-[12px] text-ink-4">
				<KeyCap char="?" /> or <KeyCap char="esc" /> to close
			</span>
		</div>
		<div class="grid grid-cols-3 gap-x-10">
			{#each columns as sections, column (column)}
				<div class="flex flex-col gap-6">
					{#each sections as section (section.head)}
						<div>
							<div class="mb-1.5 text-[11px] font-medium text-ink-4">{section.head}</div>
							{#each section.rows as row (row.label)}
								<div class="flex h-7 items-center gap-3 text-[13px]">
									<span class="flex-1 truncate text-ink-2">{row.label}</span>
									<span class="flex items-center gap-1.5">
										{#each row.keys as chord, i (i)}
											{#if i > 0}<span class="text-[11px] text-ink-4">/</span>{/if}
											<span class="flex gap-[3px]">
												{#each chord as key, j (j)}<KeyCap char={key} />{/each}
											</span>
										{/each}
									</span>
								</div>
							{/each}
						</div>
					{/each}
				</div>
			{/each}
		</div>
	</div>
</div>
