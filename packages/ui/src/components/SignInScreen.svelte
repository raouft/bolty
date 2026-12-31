<!-- Full-bleed sign-in; shares the loading screen's art so connecting flows straight into it -->
<script lang="ts">
	import type { AccountSummary } from "../core";
	import Backdrop from "./Backdrop.svelte";

	interface Props {
		signedOut: AccountSummary | null;
		connecting: boolean;
		error: string | null;
		onconnect: () => void;
		oncancel: () => void;
		onremove: (accountId: string) => void;
	}

	let { signedOut, connecting, error, onconnect, oncancel, onremove }: Props = $props();

</script>

<Backdrop class="app-root fixed inset-0">
	<main class="flex flex-col items-center">
		<h1 class="mt-5 text-[22px] font-semibold tracking-[-0.3px] [text-shadow:0_1px_12px_rgb(0_0_0/0.45)]">
			{signedOut ? "Sign in again" : "Welcome to Bolty"}
		</h1>
		<p class="mt-2 max-w-[340px] text-[14px] leading-relaxed text-white/75 [text-shadow:0_1px_12px_rgb(0_0_0/0.45)]">
			{#if signedOut}
				{signedOut.email} was signed out. Sign in to keep your mail up to date.
			{:else}
				Connect Gmail to get started. Your mail stays on this device.
			{/if}
		</p>

		<button
			type="button"
			class="mt-7 min-w-[240px] rounded-full bg-white px-6 py-2.5 text-[14px] font-semibold text-[#232529] transition-[transform,opacity] duration-150 ease-out active:scale-[0.97] disabled:opacity-70"
			disabled={connecting}
			onclick={onconnect}
		>
			{connecting ? "Waiting for Google…" : "Continue with Google"}
		</button>

		<div class="mt-3 h-5 text-[12.5px] text-white/60">
			{#if connecting}
				<button type="button" class="hover:text-white" onclick={oncancel}>Cancel</button>
			{:else if signedOut}
				<button type="button" class="hover:text-white" onclick={() => onremove(signedOut.id)}>Remove this account</button>
			{/if}
		</div>

		{#if error}
			<p class="mt-2 max-w-[340px] text-[12.5px] text-[oklch(0.85_0.09_40)]" role="alert">{error}</p>
		{/if}
	</main>
</Backdrop>
