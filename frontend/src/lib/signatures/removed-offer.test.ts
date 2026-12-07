import { describe, expect, it } from 'vitest';

import { removedSummary } from './removed-offer';

describe('removedSummary', () => {
	it('names what a restore brings back', () => {
		expect(removedSummary({ systems: 7, connections: 6, signatures: 23 })).toBe(
			'7 systems, 6 connections, 23 signatures',
		);
	});

	it('leaves out what there is none of, and counts one as one', () => {
		expect(removedSummary({ systems: 0, connections: 1, signatures: 1 })).toBe(
			'1 connection, 1 signature',
		);
	});
});
