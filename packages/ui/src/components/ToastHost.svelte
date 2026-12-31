<!-- Bottom toast with undo affordance — ported from fd-shared.jsx toast / fd-app.jsx -->
<script lang="ts">
	import { getToastState, type UndoState } from "../workspace";

	interface Props {
		/** Undo stack the "⌘Z to undo" affordance drives (caller wires it). */
		undo?: UndoState;
	}

	let { undo }: Props = $props();

	const toasts = getToastState();

	const undoClass =
		"ml-1 flex h-8 items-center gap-1.5 rounded-[8px] px-2.5 font-semibold text-ink hover:bg-bg-3 active:scale-[0.97]";

	async function runUndo() {
		if (undo?.canUndo) {
			await undo.undoLast();
		}
		toasts.dismiss();
	}
</script>

{#if toasts.current}
	{@const toast = toasts.current}
	<div
		class={[
			"flex min-h-11 items-center gap-2.5 whitespace-nowrap rounded-[14px] border border-line-2 bg-bg-2 py-1.5 pl-4 font-sans text-[13px] font-medium text-ink",
			toast.action || toast.undoable ? "pr-1.5" : "pr-4",
		]}
		style="box-shadow: 0 12px 32px oklch(0.15 0.01 60 / 0.28); animation: fadein 160ms ease;"
		role="status"
		aria-live="polite"
	>
		<span>{toast.message}</span>
		{#if toast.action}
			{@const action = toast.action}
			<button
				type="button"
				onclick={() => {
					action.run();
					toasts.dismiss();
				}}
				class={undoClass}
			>
				{action.label}
			</button>
		{:else if toast.undoable}
			<button type="button" onclick={runUndo} class={undoClass}>
				Undo<span class="font-medium text-ink-4">⌘Z</span>
			</button>
		{/if}
	</div>
{/if}
