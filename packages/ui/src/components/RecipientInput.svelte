<!-- A recipient line: chosen addresses as chips, then the one being typed, with contact suggestions
     (macOS: RecipientField.swift). The value stays "A <a@x>, b@y, typing". -->
<script lang="ts">
	import { tick } from "svelte";

	import { core, type Contact } from "../core";
	import Icon from "./Icon.svelte";

	interface Props {
		id?: string;
		value: string;
		placeholder?: string;
		input?: HTMLInputElement | null;
		onchange: (value: string) => void;
	}

	let { id, value, placeholder, input = $bindable(null), onchange }: Props = $props();

	interface Chip {
		recipient: string;
		label: string;
		email: string;
	}

	let focused = $state(false);
	let dismissed = $state(false);
	let suggestions = $state<Contact[]>([]);
	let active = $state(0);
	let chips = $state<Chip[]>([]);
	/** The committed line `chips` were parsed from. */
	let chipsFor = $state("");
	/** The address being typed; the value ends with it. */
	let typing = $state("");

	// A value changed elsewhere (a reloaded draft) has nothing half-typed.
	$effect(() => {
		if (typing && !value.endsWith(typing)) typing = "";
	});
	const committed = $derived(typing ? value.slice(0, -typing.length).replace(/[,\s]+$/, "") : value);
	const open = $derived(focused && !dismissed && suggestions.length > 0);

	$effect(() => {
		const line = committed;
		void (async () => {
			const recipients = await core.splitRecipients(line);
			const parts = await Promise.all(recipients.map((recipient) => core.recipientParts(recipient)));
			if (line !== committed) return;
			chipsFor = line;
			chips = recipients.map((recipient, i) => ({
				recipient,
				// A bare address shows as itself, not a name guessed from it.
				label: (recipient.includes("<") && parts[i].full_name) || parts[i].email,
				email: parts[i].email,
			}));
		})().catch(() => {});
	});

	$effect(() => {
		const query = typing.trim();
		if (!query) {
			suggestions = [];
			return;
		}
		const timer = setTimeout(() => {
			void core
				.searchContacts(query, 6)
				.then((list) => {
					if (typing.trim() !== query) return;
					const taken = new Set(chips.map((chip) => chip.email.toLowerCase()));
					suggestions = list.filter((contact) => !taken.has(contact.email.toLowerCase()));
					active = 0;
				})
				.catch(() => {});
		}, 80);
		return () => clearTimeout(timer);
	});

	const join = (...parts: string[]) => parts.filter(Boolean).join(", ");

	/** `;` as `,`, and where the last separator is, both outside quoted names. */
	function separators(text: string): { text: string; last: number } {
		let quoted = false;
		let last = -1;
		let out = "";
		for (let i = 0; i < text.length; i++) {
			const char = text[i];
			if (char === '"') quoted = !quoted;
			const separator = !quoted && (char === "," || char === ";");
			if (separator) last = i;
			out += separator ? "," : char;
		}
		return { text: out, last };
	}

	function type(text: string) {
		dismissed = false;
		let head = committed;
		let { text: tail, last } = separators(text);
		// A pasted "a@x, b@y" chips all but what follows the last separator.
		if (last >= 0 && tail.slice(0, last).includes("@")) {
			head = join(head, tail.slice(0, last).trim());
			tail = tail.slice(last + 1).trimStart();
		}
		typing = tail;
		onchange(join(head, tail));
	}

	function accept(contact: Contact) {
		const line = join(committed, contact.name ? `${contact.name} <${contact.email}>` : contact.email);
		typing = "";
		onchange(line);
		suggestions = [];
	}

	/** Turns what's typed into a chip, when it's an address. */
	function commit(): boolean {
		if (!typing.includes("@")) return false;
		const line = join(committed, typing.trim());
		typing = "";
		onchange(line);
		suggestions = [];
		return true;
	}

	function remove(index: number) {
		// Chips still parsing could drop a recipient just added.
		if (chipsFor !== committed) return;
		const rest = chips.filter((_, i) => i !== index).map((chip) => chip.recipient);
		onchange(join(...rest, typing));
		input?.focus();
	}

	/** Double-clicked: the chip turns back into its text, selected, for fixing or retyping. */
	async function edit(index: number) {
		if (chipsFor !== committed) return;
		const rest = chips.filter((_, i) => i !== index).map((chip) => chip.recipient);
		const recipient = chips[index].recipient;
		onchange(join(...rest, typing, recipient));
		typing = recipient;
		await tick();
		input?.focus();
		input?.select();
	}

	function keydown(event: KeyboardEvent) {
		// ⌘Enter still sends, like on macOS.
		if (event.metaKey || event.ctrlKey) return;
		if (open && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
			event.preventDefault();
			const step = event.key === "ArrowDown" ? 1 : -1;
			active = (active + step + suggestions.length) % suggestions.length;
		} else if (open && (event.key === "Enter" || event.key === "Tab")) {
			event.preventDefault();
			accept(suggestions[active]);
		} else if (open && event.key === "Escape") {
			// Closes the list, not the composer.
			event.preventDefault();
			dismissed = true;
		} else if (event.key === "Enter" || event.key === ";" || event.key === ",") {
			if (commit() || event.key !== "Enter") event.preventDefault();
		} else if (event.key === "Tab") {
			// Tab still moves on, with the address chipped.
			commit();
		} else if (event.key === "Backspace" && !typing && chips.length > 0) {
			event.preventDefault();
			remove(chips.length - 1);
		}
	}
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="relative min-w-0 flex-1" onclick={() => input?.focus()}>
	<div class="flex min-h-7 flex-wrap items-center gap-1.5">
		{#each chips as chip, i (i)}
			<span
				title={chip.recipient}
				ondblclick={() => void edit(i)}
				class="flex h-7 max-w-[260px] items-center gap-1 rounded-[7px] bg-bg-3 pl-2.5 pr-1 text-[14px] text-ink"
			>
				<span class="truncate">{chip.label}</span>
				<button
					type="button"
					tabindex="-1"
					aria-label={`Remove ${chip.label}`}
					onmousedown={(event) => event.preventDefault()}
					onclick={(event) => {
						event.stopPropagation();
						remove(i);
					}}
					class="grid size-5 shrink-0 place-items-center rounded text-ink-4 hover:bg-line hover:text-ink"
				>
					<Icon name="close" size={10} />
				</button>
			</span>
		{/each}
		<input
			{id}
			bind:this={input}
			value={typing}
			placeholder={chips.length ? "" : placeholder}
			autocomplete="off"
			role="combobox"
			aria-expanded={open}
			aria-autocomplete="list"
			aria-controls={id ? `${id}-suggestions` : undefined}
			oninput={(event) => type(event.currentTarget.value)}
			onkeydown={keydown}
			onfocus={() => (focused = true)}
			onblur={() => {
				focused = false;
				commit();
			}}
			class="min-w-[120px] flex-1 border-none bg-transparent text-ink outline-none placeholder:text-ink-4"
		/>
	</div>
	{#if open}
		<div
			id={id ? `${id}-suggestions` : undefined}
			role="listbox"
			class="absolute left-0 top-[calc(100%+8px)] z-50 flex w-[340px] flex-col gap-px rounded-[10px] border border-line-2 bg-bg-2 p-1.5"
			style="box-shadow: 0 16px 40px oklch(0.2 0.01 60 / 0.16);"
		>
			{#each suggestions as contact, i (contact.email)}
				<button
					type="button"
					role="option"
					aria-selected={i === active}
					tabindex="-1"
					onmouseenter={() => (active = i)}
					onmousedown={(event) => event.preventDefault()}
					onclick={() => accept(contact)}
					class={["flex w-full items-baseline gap-2.5 rounded-[7px] px-2.5 py-2 text-left", i === active && "bg-bg-3"]}
				>
					{#if contact.name}<span class="max-w-[60%] shrink-0 truncate text-[13px] font-medium text-ink">{contact.name}</span>{/if}
					<span class="min-w-0 truncate text-[13px] text-ink-4">{contact.email}</span>
				</button>
			{/each}
		</div>
	{/if}
</div>
