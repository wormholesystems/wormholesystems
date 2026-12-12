import { expect, gotoApp, test } from './fixtures';
import { addSystem, connect, createMap } from './arrange';
import { createIdentity, grantAccess, setCharacterPresence, skipIntroduction } from './db';

// Signatures belong to the system, not to its node: what went with a system that was
// taken off the map is offered back when it returns, and a system that was never placed
// can be scanned all the same.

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

test('only the system that came back offers, and the offer can be dismissed', async ({
	page,
	api,
}) => {
	const mapId = await createMap(api, 'E2E Restore Dismiss');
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

	// The hole never left: it says nothing about what used to hang off it.
	await gotoApp(page, `/maps/${mapId}?system=${J122515}`);
	await expect(page.getByTestId('signatures-card')).toBeVisible();
	await expect(page.getByTestId('removed-offer')).toHaveCount(0);

	await gotoApp(page, `/maps/${mapId}?system=${JITA}`);
	const offer = page.getByTestId('removed-offer');
	await expect(offer).toBeVisible();
	await offer.getByTestId('dismiss-removed').click();
	await expect(offer).toHaveCount(0);
	await expect(page.getByTestId('sig-row')).toHaveCount(0);
	await expect(page.getByTestId('edge-hit')).toHaveCount(0);

	// Gone for good, not hidden.
	await page.reload();
	await expect(page.getByTestId('signatures-card')).toBeVisible();
	await expect(page.getByTestId('removed-offer')).toHaveCount(0);
});

test('following a pilot into a system that is not on the map shows its signatures', async ({
	browser,
	api,
}) => {
	const mapId = await createMap(api, 'E2E Unplaced');
	await addSystem(api, mapId, J122515, { x: 200, y: 200 });
	// Scanned by someone before anyone placed the system.
	const added = await api.post(`/api/maps/${mapId}/signatures/add`, {
		data: { map_id: mapId, solar_system_id: JITA, signature_id: 'XYZ-789', group: 'relic' },
	});
	expect(added.ok()).toBe(true);

	const pilot = await createIdentity(47);
	await grantAccess(mapId, pilot.characterId, 'member');
	await setCharacterPresence(pilot.characterId, JITA);
	await skipIntroduction(mapId, pilot.characterId);
	const ctx = await browser.newContext();
	await ctx.addCookies([
		{ name: 'ws_session', value: pilot.session, domain: 'localhost', path: '/' },
	]);
	const settings = await ctx.request.post(`http://127.0.0.1:3000/api/maps/${mapId}/settings/user`, {
		headers: { cookie: `ws_session=${pilot.session}` },
		data: { follow_character: true },
	});
	expect(settings.ok()).toBe(true);
	const page = await ctx.newPage();
	await page.goto(`http://localhost:5173/maps/${mapId}`);
	await page.waitForSelector('html[data-hydrated="true"]');

	const unplaced = page.getByTestId('unplaced-system');
	await expect(unplaced).toContainText('Jita is not on this map');
	await expect(page.getByTestId('sig-row')).toHaveCount(1);
	await expect(page.getByTestId('sig-row')).toContainText('XYZ-789');
	await expect(page.getByTestId('system-node')).toHaveCount(1);

	await unplaced.getByTestId('add-unplaced').click();
	await expect(page.getByTestId('system-node')).toHaveCount(2);
	await expect(unplaced).toHaveCount(0);
	await expect(page.getByTestId('sig-row')).toHaveCount(1);
	await ctx.close();
});

test('a link to a system the map does not draw opens its signatures', async ({ page, api }) => {
	const mapId = await createMap(api, 'E2E Unplaced Link');
	await addSystem(api, mapId, J122515, { x: 200, y: 200 });
	const added = await api.post(`/api/maps/${mapId}/signatures/add`, {
		data: { map_id: mapId, solar_system_id: JITA, signature_id: 'XYZ-789', group: 'relic' },
	});
	expect(added.ok()).toBe(true);

	await gotoApp(page, `/maps/${mapId}?system=${JITA}`);
	await expect(page.getByTestId('unplaced-system')).toContainText('Jita is not on this map');
	await expect(page.getByTestId('sig-row')).toContainText('XYZ-789');

	// Picking a node takes the link along, as it does for any system.
	await page.getByTestId('system-node').click();
	await expect(page).toHaveURL(new RegExp(`system=${J122515}`));
	await expect(page.getByTestId('unplaced-system')).toHaveCount(0);
});

test('a system name in a panel turns the panels to that system', async ({ page, api }) => {
	const mapId = await createMap(api, 'E2E System Name');
	await addSystem(api, mapId, J122515, { x: 200, y: 200 });
	await addSystem(api, mapId, JITA, { x: 500, y: 200 });
	await gotoApp(page, `/maps/${mapId}`);

	// Not drawn: its signatures open all the same.
	const amarr = page.getByTestId('watchlist-row').filter({ hasText: 'Amarr' });
	await amarr.getByTestId('system-name').click();
	await expect(page.getByTestId('unplaced-system')).toContainText('Amarr is not on this map');
	// Routes start from it, as they do from a selected node.
	await expect(amarr.getByTestId('jump-badge')).toHaveText('0j');

	// Drawn: its node is selected.
	const jita = page.getByTestId('watchlist-row').filter({ hasText: 'Jita' });
	await jita.getByTestId('system-name').click();
	await expect(page.getByTestId('unplaced-system')).toHaveCount(0);
	await expect(page).toHaveURL(new RegExp(`system=${JITA}`));
	await expect(jita.getByTestId('jump-badge')).toHaveText('0j');
	await expect(amarr.getByTestId('jump-badge')).toHaveText('11j');
});
