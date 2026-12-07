import { describe, expect, it } from 'vitest';

import type { CharacterRef } from '$lib/api/types/CharacterRef';
import type { MapSystemView } from '$lib/api/types/MapSystemView';
import { followStep } from './follow.svelte';

const JITA = 30000142;
const AMARR = 30002187;

const systems = [
	{ kind: 'system', id: 1, solar_system_id: JITA },
	{ kind: 'system', id: 2, solar_system_id: AMARR },
	{ kind: 'ghost', id: 3 },
] as MapSystemView[];

function pilot(id: number, at: number | null, online = true): CharacterRef {
	return { character_id: id, solar_system_id: at, online } as CharacterRef;
}

describe('followStep', () => {
	it('selects where a pilot is, once, and then leaves the selection to the viewer', () => {
		const followed = new Map<number, number>();
		expect(followStep(followed, [pilot(7, JITA)], systems)).toEqual({ node: 1 });
		// Still in Jita: a click elsewhere since then is not undone.
		expect(followStep(followed, [pilot(7, JITA)], systems)).toBeNull();
	});

	it('moves with the pilot', () => {
		const followed = new Map([[7, JITA]]);
		expect(followStep(followed, [pilot(7, AMARR)], systems)).toEqual({ node: 2 });
	});

	it('follows into a system that is not on the map, and onto its node once it is drawn', () => {
		const followed = new Map<number, number>();
		const elsewhere = 30000144;
		expect(followStep(followed, [pilot(7, elsewhere)], systems)).toEqual({ unplaced: elsewhere });
		// Still there, still not drawn: a click elsewhere holds.
		expect(followStep(followed, [pilot(7, elsewhere)], systems)).toBeNull();
		const drawn = [...systems, { kind: 'system', id: 4, solar_system_id: elsewhere }];
		expect(followStep(followed, [pilot(7, elsewhere)], drawn as MapSystemView[])).toEqual({
			node: 4,
		});
	});

	it('follows off the map when the node the pilot sits in is removed', () => {
		const followed = new Map<number, number>();
		const node = followStep(followed, [pilot(7, JITA)], systems);
		expect(node).toHaveProperty('node');
		expect(followStep(followed, [pilot(7, JITA)], [])).toEqual({ unplaced: JITA });
	});

	it('ignores offline pilots and pilots nowhere', () => {
		const followed = new Map<number, number>();
		expect(followStep(followed, [pilot(7, JITA, false), pilot(8, null)], systems)).toBeNull();
	});
});
