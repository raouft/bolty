<!-- The sticky title bar of a page's scroller, shared by the reader and Settings (macOS: PageHeader.swift) -->
<script lang="ts">
	interface Props {
		title: string;
		/** The scroller is off the top: shows the divider and shadow. */
		scrolled: boolean;
		element?: HTMLElement | null;
	}

	let { title, scrolled, element = $bindable(null) }: Props = $props();
</script>

<div
	bind:this={element}
	class={[
		"sticky top-0 z-[5] -mx-8 mb-3 border-b bg-bg px-20 pb-3 pt-5 transition-[border-color,box-shadow] duration-150",
		scrolled ? "border-line shadow-[0_10px_20px_-14px_oklch(0_0_0/0.35)]" : "border-transparent",
	]}
>
	<h1 class="m-0 mx-auto w-full max-w-[680px] px-7 text-[22px] font-medium leading-[1.3] tracking-[-0.3px] text-ink">
		{title}
	</h1>
</div>
