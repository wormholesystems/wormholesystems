import { expect, gotoApp, test } from './fixtures';
import { addSystem, connect, createMap } from './arrange';

// Signatures belong to the system, not to its node: what went with a system that was
// taken off the map is offered back when it returns.

const J122515 = 31001882;
const JITA = 30000142;

test('a system put back on the map offers what was removed with it', async ({ page, api }) => {
	const mapId = await createMap(api, 'E2E Restore');
	const hole = await addSystem(api, mapId, J122515, { x: 200, y: 200 });
	const jita = await addSystem(api, mapId, JITA, { x: 500, y: 200 });
	await connect(api, mapId, hole, jita);
	const added = await api.post(`/api/maps/${mapId}/signatures/add`, {
		data: { map_id: mapId, solar_system_id: JITA, signature_id: 'ABC-123', group: 'data' },
	});
	expect(added.ok()).toBe(true);

	const removed = await api.post(`/api/maps/${mapId}/systems/remove`, {
		data: { map_id: mapId, map_solar_system_ids: [jita] },
	});
	expect(removed.ok()).toBe(true);
	await addSystem(api, mapId, JITA, { x: 500, y: 400 });

	await gotoApp(page, `/maps/${mapId}?system=${JITA}`);
	// Back, and empty.
	await expect(page.getByTestId('signatures-card')).toBeVisible();
	await expect(page.getByTestId('sig-row')).toHaveCount(0);
	await expect(page.getByTestId('edge-hit')).toHaveCount(0);
	const offer = page.getByTestId('removed-offer');
	await expect(offer).toContainText('1 connection, 1 signature');

	await offer.getByTestId('restore-removed').click();
	await expect(page.getByTestId('sig-row')).toHaveCount(1);
	await expect(page.getByTestId('sig-row')).toContainText('ABC-123');
	await expect(page.getByTestId('edge-hit')).toHaveCount(1);
	await expect(offer).toHaveCount(0);
});
