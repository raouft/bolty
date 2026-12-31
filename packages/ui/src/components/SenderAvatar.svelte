<!-- Monogram for the sender, tinted by a stable hash so the same sender always looks the same (SenderAvatar in ListSurface.swift). -->
<script lang="ts">
	import { logos } from "../workspace/logos.svelte";

	interface Props {
		name: string;
		/** Sender address: picks the tint and the BIMI logo. */
		email: string;
		size?: number;
	}

	let { name, email, size = 22 }: Props = $props();

	const TINTS = ["#6E8BD6", "#5FA37A", "#C98A4B", "#B76E9E", "#5E9FB0", "#9C7FD1", "#C0705F", "#7F9A4E"];

	const initial = $derived([...name].find((char) => /[\p{L}\p{N}]/u.test(char))?.toUpperCase() ?? "?");
	const tint = $derived.by(() => {
		let hash = 5381;
		for (const char of email.trim().toLowerCase()) hash = (Math.imul(hash, 33) + char.codePointAt(0)!) >>> 0;
		return TINTS[hash % TINTS.length];
	});
	const logo = $derived(logos.url(email));
</script>

{#if logo}
	<!-- BIMI logos are often transparent and dark; a white disc keeps them legible. -->
	<img src={logo} alt="" class="shrink-0 rounded-full bg-white object-cover" style:width="{size}px" style:height="{size}px" />
{:else}
	<span
		class="grid shrink-0 place-items-center rounded-full font-semibold text-white dark:opacity-85"
		style:width="{size}px"
		style:height="{size}px"
		style:font-size="{size * 0.48}px"
		style:background={tint}
		aria-hidden="true">{initial}</span
	>
{/if}
