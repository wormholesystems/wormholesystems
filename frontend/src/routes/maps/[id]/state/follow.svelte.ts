// "Follow me": the selection moves to wherever the viewer's tracked pilots fly.

import type { CharacterRef } from '$lib/api/types/CharacterRef';
import type { MapSystemView } from '$lib/api/types/MapSystemView';
import { trackedPilots } from '$lib/map/tracked-pilots';
import type { MapState } from './map-state.svelte';

/** Where following takes the panels: a node on the map, or a system that has none. */
export type Followed = { node: number } | { unplaced: number };

/**
 * What to select now, or null to leave the selection alone. `followed` remembers where
 * each pilot last took the selection, so clicking elsewhere holds until one of them moves;
 * it is updated for the pilots that moved. A system with no node is followed too (its
 * signatures are the map's all the same), and followed again when that changes under
 * the pilot: as a node once it has been drawn, and off the map once its node is removed.
 * The two are remembered apart, a system off the map as its id negated.
 */
export function followStep(
	followed: Map<number, number>,
	pilots: CharacterRef[],
	systems: MapSystemView[],
): Followed | null {
	let next: Followed | null = null;
	for (const pilot of pilots) {
		const systemId = pilot.online ? (pilot.solar_system_id ?? null) : null;
		if (systemId === null) continue;
		const placed = systems.find((s) => s.kind === 'system' && s.solar_system_id === systemId);
		const mark = placed ? systemId : -systemId;
		if (followed.get(pilot.character_id) === mark) continue;
		followed.set(pilot.character_id, mark);
		next = placed ? { node: placed.id } : { unplaced: systemId };
	}
	return next;
}

/** Component init only: follows while the viewer has the setting on. */
export function followCharacters(map: MapState): void {
	const followed = new Map<number, number>();
	$effect(() => {
		const settings = map.userSettings;
		if (!settings?.follow_character) return;
		const pilots = trackedPilots(map.characters.mine, settings.tracked_character_ids);
		const next = followStep(followed, pilots, map.systems.all);
		if (next === null) return;
		if ('node' in next) map.activeId = next.node;
		else map.showUnplaced(next.unplaced);
	});
}
