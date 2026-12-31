<!-- New message page: laid out like the reader, with the draft card where the thread would be. -->
<script lang="ts">
	import { closeComposer, getWorkspaceContext } from "../workspace";
	import { tooltip } from "../tooltip.svelte";

	import ComposerCard from "./ComposerCard.svelte";
	import Icon from "./Icon.svelte";

	const ws = getWorkspaceContext();
</script>

{#if ws.composer}
	<div class="relative flex min-h-0 flex-1 flex-col overflow-hidden bg-bg">
		<button
			type="button"
			onclick={() => void closeComposer(ws)}
			use:tooltip={"Close  Esc"}
			aria-label="Close"
			class="absolute left-10 top-[12px] z-10 grid size-7 place-items-center text-ink-4 hover:text-ink"
		>
			<Icon name="chevron" size={15} class="rotate-180" />
		</button>

		<div class="flex min-h-0 flex-1 flex-col overflow-y-auto px-8 pb-8">
			<div class="-mx-8 mb-3 px-20 pb-3 pt-5">
				<h1 class="m-0 mx-auto w-full max-w-[680px] truncate px-7 text-[22px] font-medium leading-[1.3] tracking-[-0.3px] text-ink">
					{ws.composer.draft.subject || "New message"}
				</h1>
			</div>
			<main class="mx-auto flex min-h-0 w-full max-w-[680px] flex-col">
				<ComposerCard />
			</main>
		</div>
	</div>
{/if}
