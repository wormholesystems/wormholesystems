import type { RemovedOffer } from '$lib/api/types/RemovedOffer';

function count(n: number, noun: string): string | null {
	if (n === 0) return null;
	return `${n} ${noun}${n === 1 ? '' : 's'}`;
}

/** "7 systems, 6 connections, 23 signatures", leaving out what there is none of. */
export function removedSummary(
	offer: Pick<RemovedOffer, 'systems' | 'connections' | 'signatures'>,
) {
	return [
		count(offer.systems, 'system'),
		count(offer.connections, 'connection'),
		count(offer.signatures, 'signature'),
	]
		.filter((part) => part !== null)
		.join(', ');
}
