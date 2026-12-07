<script lang="ts">
	// A system's name wherever a panel shows one: click it and the panels turn to that
	// system, its node where the tab draws it and the system off the map where it does not.
	// Only works on the map screen, which is where the panels are.
	import type { Snippet } from 'svelte';
	import type { HTMLButtonAttributes } from 'svelte/elements';

	import { cn } from '$lib/utils';
	import { getMapContext } from './context';

	let {
		solarSystemId,
		class: className,
		children,
		...rest
	}: Omit<HTMLButtonAttributes, 'onclick' | 'type' | 'disabled'> & {
		/** Left out for a row that names no system yet: the name is then only text. */
		solarSystemId: number | null | undefined;
		children: Snippet;
	} = $props();

	// A getter, so the context value registered at init survives the page swapping maps.
	const getMap = getMapContext();
	const map = $derived(getMap());

	function show(event: MouseEvent) {
		// The row may have a click of its own (expand, pick); this is not that.
		event.stopPropagation();
		if (solarSystemId != null) map.showSystem(solarSystemId);
	}
</script>

<button
	type="button"
	class={cn(
		'min-w-0 truncate text-left enabled:hover:text-foreground enabled:hover:underline',
		className,
	)}
	data-testid="system-name"
	disabled={solarSystemId == null}
	onclick={show}
	{...rest}
>
	{@render children()}
</button>
