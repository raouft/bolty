import { quintOut } from "svelte/easing";

interface SettleOptions {
	/** Scale it starts and ends at; 1 only fades. */
	from: number;
	/** Milliseconds to arrive and to leave. */
	enter: number;
	leave: number;
}

/** Fades in while growing to its size; leaves the same way, quicker (macOS: Theme.swift `settle`). */
export function settle(_node: HTMLElement, { from, enter, leave }: SettleOptions) {
	const still = from === 1 || matchMedia("(prefers-reduced-motion: reduce)").matches;
	return ({ direction }: { direction?: "in" | "out" } = {}) => ({
		duration: direction === "in" ? enter : leave,
		easing: quintOut,
		css: (t: number) => `opacity: ${t};${still ? "" : ` transform: scale(${from + (1 - from) * t});`}`,
	});
}
