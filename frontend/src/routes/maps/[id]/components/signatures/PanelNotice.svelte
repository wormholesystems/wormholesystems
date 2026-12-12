<script lang="ts">
	// A line over the signature list saying something about the system, with the one thing
	// to do about it, and a way to wave it off where there is one.
	import type { Snippet } from 'svelte';

	import { Button } from '$lib/components/ui/button';

	let {
		testid,
		action,
		actionTestid,
		onclick,
		dismiss,
		dismissTestid,
		ondismiss,
		children,
	}: {
		testid: string;
		/** The button's label. Left out, the line only says. */
		action?: string;
		actionTestid?: string;
		onclick?: () => void;
		/** The label of a second, quieter button that turns the line down. */
		dismiss?: string;
		dismissTestid?: string;
		ondismiss?: () => void;
		children: Snippet;
	} = $props();
</script>

<div
	class="flex items-center justify-between gap-2 border-b border-border/30 px-3 py-1.5 text-[11px] text-muted-foreground"
	data-testid={testid}
>
	<span>{@render children()}</span>
	{#if action || dismiss}
		<span class="flex shrink-0 items-center gap-1">
			{#if dismiss}
				<Button
					variant="ghost"
					size="sm"
					class="h-6 px-2 text-[11px]"
					data-testid={dismissTestid}
					onclick={ondismiss}
				>
					{dismiss}
				</Button>
			{/if}
			{#if action}
				<Button
					variant="outline"
					size="sm"
					class="h-6 px-2 text-[11px]"
					data-testid={actionTestid}
					{onclick}
				>
					{action}
				</Button>
			{/if}
		</span>
	{/if}
</div>
