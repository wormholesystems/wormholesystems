import { describe, expect, it } from 'vitest';

import type { MapSystemView } from '$lib/api/types/MapSystemView';
import { deepLinkTarget, systemParamUrl } from './deep-link';

const systems = [
	{ kind: 'system', id: 1, solar_system_id: 30000142 },
	{ kind: 'ghost', id: 2 },
] as MapSystemView[];

describe('deepLinkTarget', () => {
	it('resolves the param to its node', () => {
		expect(deepLinkTarget(systems, '30000142')).toEqual({ node: 1 });
	});

	it('resolves a system the tab does not draw to the system itself', () => {
		expect(deepLinkTarget(systems, '30002187')).toEqual({ unplaced: 30002187 });
	});

	it('ignores what names no solar system', () => {
		expect(deepLinkTarget(systems, null)).toBeNull();
		expect(deepLinkTarget(systems, 'jita')).toBeNull();
		expect(deepLinkTarget(systems, '2')).toBeNull();
		expect(deepLinkTarget(systems, '30000142.5')).toBeNull();
	});
});

describe('systemParamUrl', () => {
	it('writes the param without touching the rest of the url', () => {
		const url = systemParamUrl(new URL('https://x.test/maps/7?panel=sigs'), 30000142);
		expect(url?.searchParams.get('system')).toBe('30000142');
		expect(url?.searchParams.get('panel')).toBe('sigs');
	});

	it('answers null when the param is already current', () => {
		expect(systemParamUrl(new URL('https://x.test/maps/7?system=30000142'), 30000142)).toBeNull();
	});
});
