<!-- Every dropdown menu (macOS: Dropdown.swift). One open at a time via ws.openMenu; any click
     outside the panel lands on the window-wide backdrop, which closes it and swallows the click. -->
<script lang="ts">
	import type { Snippet } from "svelte";

	import { getWorkspaceContext, type MenuId } from "../workspace";

	interface Props {
		id: MenuId;
		align: "left" | "right";
		width: number;
		/** Opens upward, for triggers near the bottom. */
		above?: boolean;
		children: Snippet;
	}

	let { id, align, width, above = false, children }: Props = $props();

	const ws = getWorkspaceContext();
</script>

{#if ws.openMenu === id}
	<div class="fixed inset-0 z-40" onclick={() => (ws.openMenu = null)} aria-hidden="true"></div>
	<div
		role="menu"
		class={[
			"absolute z-50 flex flex-col gap-px rounded-[10px] border border-line-2 bg-bg-2 p-1.5",
			above ? "bottom-[calc(100%+8px)]" : "top-[calc(100%+8px)]",
			align === "left" ? "left-0" : "right-0",
		]}
		style="width: {width}px; box-shadow: 0 16px 40px oklch(0.2 0.01 60 / 0.16);"
	>
		{@render children()}
	</div>
{/if}
