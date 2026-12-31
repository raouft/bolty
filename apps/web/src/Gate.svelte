<!-- Shown instead of the app while the Bolty extension, which runs the engine, can't be reached. -->
<script lang="ts">
	import { Backdrop } from "@bolty/ui";
	import type { ExtensionStatus } from "./extension";
	import { STORE_URL } from "./extension";

	let { status }: { status: Exclude<ExtensionStatus, { state: "ready" }> } = $props();

	// Only Chromium browsers run the extension.
	const chromium = typeof navigator !== "undefined" && /Chrome\//.test(navigator.userAgent);

	const copy = $derived(
		status.state === "outdated"
			? {
					title: "Update the Bolty extension",
					body: "This version of Bolty needs a newer extension. Chrome updates it on its own within a few hours, or right away from chrome://extensions → Update.",
				}
			: status.state === "newer"
				? {
						// The extension ships before this page redeploys, so a reload alone can still serve the old page.
						title: "Bolty is updating",
						body: "Your extension is a step ahead of this page. The new page goes live within two hours; until then, open Bolty from the toolbar.",
					}
				: chromium
					? {
							title: "Add Bolty to Chrome",
							body: "Bolty keeps your mail on this computer. The extension syncs it and this page shows it.",
						}
					: { title: "Bolty runs in Chrome", body: "Open this page in Chrome, Arc, Brave or Edge with the Bolty extension." },
	);

	$effect(() => {
		document.documentElement.classList.toggle("dark", matchMedia("(prefers-color-scheme: dark)").matches);
	});
</script>

<Backdrop>
	<main class="flex flex-col items-center">
		<h1 class="mt-5 text-[22px] font-semibold tracking-[-0.3px] [text-shadow:0_1px_12px_rgb(0_0_0/0.45)]">{copy.title}</h1>
		<p class="mt-2 max-w-[340px] text-[14px] leading-relaxed text-white/75 [text-shadow:0_1px_12px_rgb(0_0_0/0.45)]">
			{copy.body}
		</p>
		{#if status.state === "missing" && chromium}
			<a
				href={STORE_URL}
				class="mt-7 min-w-[240px] rounded-full bg-white px-6 py-2.5 text-[14px] font-semibold text-[#232529] no-underline transition-transform duration-150 ease-out active:scale-[0.97]"
			>
				Add to Chrome
			</a>
			<button type="button" class="mt-3 text-[12.5px] text-white/60 hover:text-white" onclick={() => location.reload()}>
				Already installed? Reload
			</button>
		{:else if status.state !== "missing"}
			<button
				type="button"
				class="mt-7 min-w-[240px] rounded-full bg-white px-6 py-2.5 text-[14px] font-semibold text-[#232529] transition-transform duration-150 ease-out active:scale-[0.97]"
				onclick={() => location.reload()}
			>
				Reload
			</button>
		{/if}
	</main>
</Backdrop>
