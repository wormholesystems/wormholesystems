// The `?system=` deep link: resolving it into what the panels show once, then keeping it
// written. It names a solar system, so it also reaches one the tab has no node for.
// Only ever writes the param; clearing it would race the load-time restore, which
// reads `?system=` before the map data has arrived and an active system exists.

import type { MapSystemView } from '$lib/api/types/MapSystemView';
import { solarSystemId } from '$lib/map/system';
import type { Followed } from './follow.svelte';

// The ids EVE gives solar systems, so a stray number is not asked about.
const FIRST_SOLAR_SYSTEM = 30_000_000;
const LAST_SOLAR_SYSTEM = 32_999_999;

/**
 * What a `?system=` param points at: the node this tab draws for the system, else the
 * system itself, off the map. Null when it names no system at all.
 */
export function deepLinkTarget(systems: MapSystemView[], param: string | null): Followed | null {
	const wanted = Number(param);
	if (!Number.isInteger(wanted) || wanted < FIRST_SOLAR_SYSTEM || wanted > LAST_SOLAR_SYSTEM) {
		return null;
	}
	const node = systems.find((s) => solarSystemId(s) === wanted);
	return node ? { node: node.id } : { unplaced: wanted };
}

/** A copy of `url` with `?system=` pointing at the active system, or null when it already does. */
export function systemParamUrl(url: URL, activeSolarSystemId: number): URL | null {
	if (url.searchParams.get('system') === String(activeSolarSystemId)) return null;
	const next = new URL(url);
	next.searchParams.set('system', String(activeSolarSystemId));
	return next;
}
