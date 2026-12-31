<!-- The composer's formatting buttons, lit for what the caret is in (macOS: FormatBar.swift). -->
<script module lang="ts">
	export type TextFormat = "bold" | "italic" | "underline" | "strike" | "bulleted" | "numbered" | "link" | "clearformat";
</script>

<script lang="ts">
	import { tooltip } from "../tooltip.svelte";

	import Icon from "./Icon.svelte";

	interface Props {
		active: TextFormat[];
		onformat: (format: TextFormat) => void;
	}

	let { active, onformat }: Props = $props();

	const GROUPS: { format: TextFormat; label: string; key?: string }[][] = [
		[
			{ format: "bold", label: "Bold", key: "⌘B" },
			{ format: "italic", label: "Italic", key: "⌘I" },
			{ format: "underline", label: "Underline", key: "⌘U" },
			{ format: "strike", label: "Strikethrough", key: "⌘⇧X" },
		],
		[
			{ format: "bulleted", label: "Bulleted list", key: "⌘⇧8" },
			{ format: "numbered", label: "Numbered list", key: "⌘⇧7" },
		],
		[
			{ format: "link", label: "Link", key: "⌘K" },
			{ format: "clearformat", label: "Clear formatting" },
		],
	];
</script>

<div role="toolbar" aria-label="Formatting" class="flex items-center max-sm:order-last">
	{#each GROUPS as group, i (i)}
		{#if i}<span class="mx-1.5 h-4 w-px bg-line"></span>{/if}
		{#each group as { format, label, key } (format)}
			{@const on = active.includes(format)}
			<button
				type="button"
				aria-label={label}
				aria-pressed={format === "clearformat" ? undefined : on}
				use:tooltip={key ? `${label}  ${key}` : label}
				onmousedown={(event) => {
					// The message keeps the keyboard and its selection.
					event.preventDefault();
				}}
				onclick={() => onformat(format)}
				class={["grid size-7 place-items-center rounded-[7px] hover:text-ink", on ? "bg-bg-3 text-ink" : "text-ink-4"]}
			>
				<Icon name={format} size={15} />
			</button>
		{/each}
	{/each}
</div>
