// Keeping the `?system=` deep link and the active system in step, for the map screen.

import { afterNavigate, replaceState } from '$app/navigation';
import { page } from '$app/state';

import { deepLinkTarget, systemParamUrl } from './deep-link';
import type { MapState } from './map-state.svelte';

/**
 * Component init only. The link activates its system once the graph is in, once per tab
 * shown, and from then on the param follows the system the panels show, on the map or not. It is only ever written: clearing
 * it would race the load-time restore, which reads it before the map data has arrived.
 */
export function syncDeepLink(map: MapState): void {
	let appliedFor: number | null = null;
	$effect(() => {
		// The graph of the tab in view, not the one a switch is just leaving.
		if (appliedFor === map.mapId || map.data?.map.id !== map.mapId) return;
		appliedFor = map.mapId;
		// Only when nothing is shown yet: a pilot followed off the map got there first.
		if (map.activeId !== null || map.unplacedId !== null) return;
		const target = deepLinkTarget(map.systems.all, page.url.searchParams.get('system'));
		if (target === null) return;
		if ('node' in target) map.activeId = target.node;
		// What the map knows of a system it does not draw is for its members to read.
		else if (map.signedIn) map.showUnplaced(target.unplaced);
	});

	// `replaceState` throws until the router has started. The screen is usually mounted
	// after that (the page imports it once hydrated), and then `afterNavigate` has already
	// fired for the first load and will not again; when it is mounted before, the write
	// throws and the next navigation event runs it again.
	let navigations = $state(0);
	afterNavigate(() => navigations++);

	$effect(() => {
		void navigations;
		const shown = map.shownSolarSystemId;
		if (shown === null) return;
		const url = systemParamUrl(page.url, shown);
		if (!url) return;
		try {
			replaceState(url, {});
		} catch {
			// The router has not started yet; `afterNavigate` brings this back once it has.
		}
	});
}
