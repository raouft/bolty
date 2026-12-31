<!-- Fixed bottom bar for sync errors/warnings/info — replaces the old navbar pill messaging -->
<script lang="ts">
	import { getUiPlatform } from "../platform";
	import { connectAccount, getWorkspaceContext } from "../workspace";

	import Icon from "./Icon.svelte";

	const ws = getWorkspaceContext();

	const notice = $derived(ws.bottomSyncNotice);

	const actionClass = "-my-1 rounded-full border border-line-2 px-2.5 py-0.5 font-medium text-ink hover:bg-bg-2";
	const errorActionClass =
		"-my-1 shrink-0 rounded-full border border-current/40 px-2.5 py-0.5 font-medium hover:bg-current/10 disabled:opacity-50";

	const toneStyles = {
		info: "border-line bg-panel text-ink-2",
		warning:
			"border-[oklch(0.8_0.12_85)] bg-[oklch(0.97_0.04_95)] text-[oklch(0.4_0.1_75)] dark:bg-[oklch(0.28_0.05_85)] dark:text-[oklch(0.88_0.1_95)]",
		error:
			"border-[oklch(0.75_0.12_25)] bg-[oklch(0.97_0.03_25)] text-[oklch(0.42_0.16_25)] dark:bg-[oklch(0.28_0.07_25)] dark:text-[oklch(0.88_0.08_25)]",
	} as const;
</script>

{#if notice}
	<div
			class={[
				"flex max-w-[640px] items-center gap-2.5 rounded-[10px] border px-3.5 py-2 font-sans text-[12.5px] shadow-lg",
				toneStyles[notice.tone],
			]}
			role={notice.tone === "error" ? "alert" : "status"}
			aria-live={notice.tone === "error" ? "assertive" : "polite"}
		>
			<Icon
				name={notice.tone === "info" ? "clock" : "warn"}
				size={14}
			/>
			<span class="min-w-0 flex-1">{notice.message}</span>
			{#if "update" in notice}
				<button type="button" class={actionClass} onclick={() => getUiPlatform().applyUpdate()}>Restart</button>
			{/if}
			{#if "signIn" in notice && notice.signIn}
				{@const email = notice.signIn}
				<button type="button" class={errorActionClass} disabled={ws.accountConnectInFlight} onclick={() => void connectAccount(ws, email)}>
					Sign in
				</button>
			{/if}
			{#if "dismiss" in notice}
				<button
					type="button"
					class="-my-1 -mr-1.5 grid size-6 shrink-0 place-items-center rounded-[6px] hover:bg-current/10"
					aria-label="Dismiss"
					onclick={notice.dismiss}
				>
					<Icon name="close" size={13} />
				</button>
			{/if}
		</div>
{/if}
