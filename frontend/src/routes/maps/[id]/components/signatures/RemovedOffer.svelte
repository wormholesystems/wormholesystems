<script lang="ts" module>
	// One toast per removal per page, however often the panel is turned to the system.
	const announced = new Set<string>();
	// Only a system that was just put back is announced. One that has sat on the map since
	// keeps the line over the list, without a toast on every reload.
	const JUST_PLACED_MS = 5 * 60_000;
</script>

<script lang="ts">
	// A system that was taken off the map and is on it again comes back empty. What went
	// with it is kept for a while, and this is the offer to bring it back or let it go: a
	// line over the list, and a toast for whoever is not looking at the panel. Only the
	// system that came back makes it; one that never left has nothing to say.
	import { createQuery } from '@tanstack/svelte-query';
	import { toast } from 'svelte-sonner';

	import { q } from '$lib/api/queries';
	import { timeAgo } from '$lib/format';
	import { ticking } from '$lib/now.svelte';
	import { removedSummary } from '$lib/signatures/removed-offer';
	import type { MapState } from '../../state/map-state.svelte';
	import PanelNotice from './PanelNotice.svelte';

	let {
		map,
		solarSystemId,
		label,
	}: {
		map: MapState;
		solarSystemId: number;
		label: string;
	} = $props();

	const clock = ticking(60_000);
	const query = createQuery(() => q.removedOffer(map.mapId, solarSystemId));
	const offer = $derived(query.data ?? null);

	$effect(() => {
		if (offer === null) return;
		if (Date.now() - Date.parse(offer.placed_at) > JUST_PLACED_MS) return;
		const id = `${map.rootId}:${offer.solar_system_id}:${offer.removed_at}`;
		if (announced.has(id)) return;
		announced.add(id);
		// The toast outlives the panel turning to another system or tab: it restores what
		// it announced, not what is in view when it is clicked.
		const { mapId } = map;
		const system = offer.solar_system_id;
		toast(`${label} was on the map before`, {
			description: `${removedSummary(offer)} can be restored.`,
			action: { label: 'Restore', onClick: () => map.signatures.restoreRemoved(system, mapId) },
		});
	});
</script>

{#if offer !== null}
	<PanelNotice
		testid="removed-offer"
		action="Restore"
		actionTestid="restore-removed"
		onclick={() => map.signatures.restoreRemoved(solarSystemId)}
		dismiss="Dismiss"
		dismissTestid="dismiss-removed"
		ondismiss={() => map.signatures.dismissRemoved(solarSystemId)}
	>
		Removed {timeAgo(offer.removed_at, clock.current)}: {removedSummary(offer)}
	</PanelNotice>
{/if}
