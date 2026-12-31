<!-- On/off switch (macOS: Toggle in Features/Settings/SettingsView.swift). Space and Enter flip it. -->
<script lang="ts">
	interface Props {
		checked: boolean;
		label: string;
		onchange: (checked: boolean) => void;
	}

	let { checked, label, onchange }: Props = $props();
</script>

<button
	type="button"
	role="switch"
	aria-checked={checked}
	aria-label={label}
	onclick={() => onchange(!checked)}
	class={[
		"relative h-5 w-9 shrink-0 rounded-full outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2 focus-visible:ring-offset-panel motion-reduce:transition-none",
		checked ? "bg-accent" : "bg-line-2 hover:bg-ink-4",
	]}
>
	<span
		class={[
			"absolute left-0.5 top-0.5 size-4 rounded-full bg-white shadow-sm transition-transform duration-150 motion-reduce:transition-none",
			checked && "translate-x-4",
		]}
	></span>
</button>
