<!-- Inline date and time picker for custom snooze and send-later times (macOS: the graphical DatePicker in SnoozeDialog) -->
<script lang="ts">
	import { CalendarDate, Time, today, getLocalTimeZone } from "@internationalized/date";
	import { Calendar, TimeField } from "bits-ui";

	import Icon from "./Icon.svelte";

	interface Props {
		/** Local time in ms. */
		value: number;
		onchange: (value: number) => void;
	}

	let { value, onchange }: Props = $props();

	const asDate = $derived(new Date(value));
	const day = $derived(new CalendarDate(asDate.getFullYear(), asDate.getMonth() + 1, asDate.getDate()));
	const time = $derived(new Time(asDate.getHours(), asDate.getMinutes()));

	function emit(nextDay: CalendarDate, nextTime: Time) {
		onchange(new Date(nextDay.year, nextDay.month - 1, nextDay.day, nextTime.hour, nextTime.minute).getTime());
	}

	const navClass = "grid size-7 place-items-center rounded-[6px] text-ink-3 hover:bg-bg-2 hover:text-ink";
</script>

<div class="flex flex-col gap-3">
	<Calendar.Root
		type="single"
		value={day}
		onValueChange={(next) => next && emit(new CalendarDate(next.year, next.month, next.day), time)}
		minValue={today(getLocalTimeZone())}
		weekdayFormat="narrow"
		fixedWeeks
	>
		{#snippet children({ months, weekdays })}
			<Calendar.Header class="mb-1 flex items-center justify-between">
				<Calendar.Heading class="pl-1 text-[13px] font-medium text-ink" />
				<div class="flex gap-0.5">
					<Calendar.PrevButton class={[navClass, "disabled:pointer-events-none disabled:opacity-30"]} aria-label="Previous month">
						<Icon name="chevron" size={13} class="rotate-180" />
					</Calendar.PrevButton>
					<Calendar.NextButton class={navClass} aria-label="Next month">
						<Icon name="chevron" size={13} />
					</Calendar.NextButton>
				</div>
			</Calendar.Header>
			{#each months as month (month.value.toString())}
				<Calendar.Grid class="w-full border-collapse">
					<Calendar.GridHead>
						<Calendar.GridRow class="grid grid-cols-7">
							{#each weekdays as weekday, index (index)}
								<Calendar.HeadCell class="py-1 text-[11px] font-medium text-ink-4">{weekday}</Calendar.HeadCell>
							{/each}
						</Calendar.GridRow>
					</Calendar.GridHead>
					<Calendar.GridBody>
						{#each month.weeks as week, index (index)}
							<Calendar.GridRow class="grid grid-cols-7">
								{#each week as date (date.toString())}
									<Calendar.Cell {date} month={month.value} class="grid place-items-center p-px">
										<Calendar.Day
											class="grid h-8 w-full place-items-center rounded-[7px] text-[12.5px] tabular-nums text-ink hover:bg-bg-2 data-[disabled]:pointer-events-none data-[disabled]:text-ink-4 data-[disabled]:opacity-50 data-[outside-month]:pointer-events-none data-[outside-month]:opacity-0 data-[today]:font-semibold data-[today]:not-data-[selected]:text-accent data-[selected]:bg-accent data-[selected]:font-medium data-[selected]:text-white data-[selected]:hover:bg-accent"
										/>
									</Calendar.Cell>
								{/each}
							</Calendar.GridRow>
						{/each}
					</Calendar.GridBody>
				</Calendar.Grid>
			{/each}
		{/snippet}
	</Calendar.Root>

	<div class="flex items-center gap-2 border-t border-line pt-3">
		<span class="flex-1 pl-1 text-[12px] text-ink-3">Time</span>
		<TimeField.Root
			value={time}
			onValueChange={(next) => next && emit(day, new Time(next.hour, next.minute))}
			hourCycle={12}
			granularity="minute"
		>
			<TimeField.Input
				class="flex items-center rounded-[6px] border border-line bg-bg-2 px-2 py-1 font-mono text-[12px] text-ink focus-within:border-accent"
			>
				{#snippet children({ segments })}
					{#each segments as { part, value: text }, index (index)}
						<TimeField.Segment
							{part}
							class={[
								"rounded-[3px] px-px tabular-nums outline-none focus:bg-accent focus:text-white",
								part === "literal" && "text-ink-4",
							]}
						>
							{text}
						</TimeField.Segment>
					{/each}
				{/snippet}
			</TimeField.Input>
		</TimeField.Root>
	</div>
</div>
