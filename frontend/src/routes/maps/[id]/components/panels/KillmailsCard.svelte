<script lang="ts">
	// What has died in the chain lately: whether anything is hunting here, and whether it was
	// worth anything.
	import FilterIcon from '@lucide/svelte/icons/list-filter';
	import {
		zkillboardAllianceUrl,
		zkillboardCharacterUrl,
		zkillboardCorporationUrl,
		zkillboardKillUrl,
		zkillboardShipUrl,
		zkillboardSystemUrl,
	} from '$lib/map/external-links';
	import { solarSystemId, toSearchResult } from '$lib/map/system';
	import type { KillmailScope } from '$lib/api/types/KillmailScope';

	import { createQuery } from '@tanstack/svelte-query';

	import { q } from '$lib/api/queries';
	import { KILLMAIL_FILTERS } from '$lib/map/killmails';
	import { ticking } from '$lib/now.svelte';
	import type { KillParty } from '$lib/api/types/KillParty';
	import type { MapKillmail } from '$lib/api/types/MapKillmail';
	import type { SystemSearchResult } from '$lib/api/types/SystemSearchResult';
	import ClassBadge from '$lib/components/ClassBadge.svelte';
	import EveImage from '$lib/components/EveImage.svelte';
	import MapPanel from '$lib/components/map-panel/MapPanel.svelte';
	import MapPanelContent from '$lib/components/map-panel/MapPanelContent.svelte';
	import MapPanelHeader from '$lib/components/map-panel/MapPanelHeader.svelte';
	import SystemMenu from '../system-menu/SystemMenu.svelte';
	import SystemMenuButton from '../system-menu/SystemMenuButton.svelte';
	import { Button } from '$lib/components/ui/button';
	import * as DropdownMenu from '$lib/components/ui/dropdown-menu';
	import * as Tooltip from '$lib/components/ui/tooltip';
	import { formatIsk, iskSeverity, timeAgo } from '$lib/format';
	import { cn } from '$lib/utils';
	import { clearHover, hoverSystem } from '../../state/map-hover';
	import {
		ISK_TONE,
		crowdLabel,
		crowdTone,
		partyName,
		partyOrg,
		systemKey,
	} from './killmail-presentation';
	import type { MapState } from '../../state/map-state.svelte';
	import Hint from '$lib/components/Hint.svelte';

	let { map }: { map: MapState } = $props();

	// The list itself arrives by push; this is only the clock.
	const clock = ticking(30_000);
	const now = $derived(clock.current);

	const filter = $derived(map.userSettings?.killmail_filter ?? 'all');
	// Only a card that follows the selection cares what is selected. Any other filter
	// leaves it out of the key, so clicking around the map doesn't refetch the list.
	const followsSelection = $derived(filter === 'selected_system');
	const selected = $derived(
		followsSelection && map.activeSystem ? solarSystemId(map.activeSystem) : null,
	);
	const awaitingSelection = $derived(followsSelection && selected === null);

	// Adding a system is as much a change as a fresh kill arriving, so the systems are part
	// of the key; a live kill refetches through the same filter rather than landing as is.
	const killsQuery = createQuery(() => ({
		...q.mapKillmails(map.mapId, filter, selected, systemKey(map.systems.all)),
		// With nothing selected there is nothing to ask for.
		enabled: !awaitingSelection,
	}));
	const kills = $derived(killsQuery.data ?? []);

	function setFilter(value: KillmailScope) {
		map.patchUserSettings({ killmail_filter: value });
	}

	/** The row's system in the shape the context menu wants, from the payload. */
	function systemOf(kill: MapKillmail): SystemSearchResult {
		return toSearchResult({
			id: kill.solar_system_id,
			name: kill.system_name,
			security: kill.security_status,
			region: kill.region,
			wormhole_class_id: kill.wormhole_class_id ?? null,
		});
	}

	/** The map's own name for the system, when it has one. */
	function aliasOf(kill: MapKillmail): string | null {
		return map.systems.all.find((s) => solarSystemId(s) === kill.solar_system_id)?.alias ?? null;
	}

	function hover(kill: MapKillmail, on: boolean) {
		if (on) hoverSystem(map, kill.solar_system_id);
		else clearHover(map);
	}

	/** Everything on a row that goes to zKillboard opens beside the map, not over it. */
	const LINK = { target: '_blank', rel: 'noopener' } as const;

	/** The page of whoever the pilot flies for: the alliance first, as the row names it. */
	function orgUrl(party: KillParty): string | null {
		if (party.alliance_id) return zkillboardAllianceUrl(party.alliance_id);
		if (party.corporation_id) return zkillboardCorporationUrl(party.corporation_id);
		return null;
	}
</script>

<!-- Who a pilot flies for: the alliance when there is one, else the corporation. A ticker
     while the card is narrow, the whole name once there is room for it. -->
{#snippet org(party: KillParty, testid: string)}
	{@const href = orgUrl(party)}
	{@const ticker = party.alliance_ticker ?? party.corporation_ticker}
	{@const name = party.alliance_name ?? party.corporation_name}
	{#if href && ticker}
		<a
			class={cn(
				'min-w-0 truncate font-mono text-[10px] text-muted-foreground hover:underline',
				name && '@min-[1000px]:hidden',
			)}
			{href}
			data-testid={testid}
			{...LINK}
		>
			[{ticker}]
		</a>
	{/if}
	{#if href && name}
		<Hint text={partyOrg(party)} clippedOnly focusable={false}>
			{#snippet child({ props })}
				<a
					class="hidden min-w-0 shrink-[20] truncate text-[10px] text-muted-foreground hover:underline @min-[1000px]:inline"
					{href}
					data-testid="{testid}-name"
					{...LINK}
					{...props}
				>
					{name}
				</a>
			{/snippet}
		</Hint>
	{/if}
{/snippet}

<MapPanel testid="killmails-card">
	<MapPanelHeader>
		<span class="inline-flex items-center gap-2">
			Killmails
			{#if kills.length > 0}
				<span class="font-mono text-amber-400">{kills.length}</span>
			{/if}
		</span>
		{#snippet actions()}
			<DropdownMenu.Root>
				<DropdownMenu.Trigger>
					{#snippet child({ props })}
						<Button
							{...props}
							variant="ghost"
							size="icon"
							class="size-6"
							aria-label="Filter killmails"
							data-testid="killmail-filter"
						>
							<FilterIcon />
						</Button>
					{/snippet}
				</DropdownMenu.Trigger>
				<DropdownMenu.Content align="end">
					<DropdownMenu.Group>
						{#each KILLMAIL_FILTERS as option (option.value)}
							<DropdownMenu.CheckboxItem
								checked={filter === option.value}
								onCheckedChange={() => setFilter(option.value)}
								data-testid="killmail-filter-{option.value}"
							>
								{option.label}
							</DropdownMenu.CheckboxItem>
						{/each}
					</DropdownMenu.Group>
				</DropdownMenu.Content>
			</DropdownMenu.Root>
		{/snippet}
	</MapPanelHeader>

	<MapPanelContent>
		{#if awaitingSelection}
			<p class="px-3 py-4 text-xs text-muted-foreground" data-testid="killmails-select-hint">
				Select a system on the map to see its killmails.
			</p>
		{:else if kills.length === 0}
			<p class="px-3 py-4 text-xs text-muted-foreground" data-testid="killmails-empty">
				{followsSelection
					? 'Nothing has died in this system in the last week.'
					: 'Nothing has died in these systems in the last week.'}
			</p>
		{:else}
			<div class="@container flex flex-col">
				{#each kills as kill (kill.id)}
					{@const alias = aliasOf(kill)}
					{#snippet row()}
						<!-- Every name is a link to its own page on zKillboard, and every one of them
						     truncates: what does not fit is cut short, never pushed out of the card.
						     What is shown grows with the card, not the window. -->
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div
							class="flex min-w-0 items-center gap-2 border-b border-border/30 px-3 py-1 text-xs last:border-b-0 hover:bg-muted/30"
							data-testid="killmail-row"
							data-kill={kill.id}
							onmouseenter={() => hover(kill, true)}
							onmouseleave={() => hover(kill, false)}
						>
							<span class="flex shrink-0 items-center gap-1">
								{#if kill.victim.ship_type_id}
									<Hint text={`Lost ${kill.victim.ship_name ?? 'a ship'}: open the kill`} label>
										{#snippet child({ props })}
											<a href={zkillboardKillUrl(kill.id)} {...LINK} {...props}>
												<EveImage
													kind="type"
													id={kill.victim.ship_type_id!}
													class="size-5 rounded"
												/>
											</a>
										{/snippet}
									</Hint>
								{/if}
								{#if kill.victim.character_id}
									<Hint text={partyName(kill.victim)} label>
										{#snippet child({ props })}
											<a
												href={zkillboardCharacterUrl(kill.victim.character_id!)}
												{...LINK}
												{...props}
											>
												<EveImage
													kind="character"
													id={kill.victim.character_id!}
													class="size-5 rounded"
												/>
											</a>
										{/snippet}
									</Hint>
								{/if}
							</span>

							<!-- Who died: the ship is the kill, the pilot and the flag are their own. -->
							<span
								class="flex min-w-0 flex-[3] items-baseline gap-1.5"
								data-testid="killmail-victim-block"
							>
								<Hint text={kill.victim.ship_name ?? ''} clippedOnly focusable={false}>
									{#snippet child({ props })}
										<a
											class="min-w-0 truncate hover:underline"
											href={zkillboardKillUrl(kill.id)}
											data-testid="killmail-victim"
											{...LINK}
											{...props}
										>
											{kill.victim.ship_name ?? 'Unknown ship'}
										</a>
									{/snippet}
								</Hint>
								{#if kill.victim.character_id && kill.victim.character_name}
									<Hint text={kill.victim.character_name} clippedOnly focusable={false}>
										{#snippet child({ props })}
											<a
												class="hidden min-w-0 shrink-[20] truncate text-muted-foreground hover:underline @min-[620px]:inline"
												href={zkillboardCharacterUrl(kill.victim.character_id!)}
												data-testid="killmail-victim-pilot"
												{...LINK}
												{...props}
											>
												{kill.victim.character_name}
											</a>
										{/snippet}
									</Hint>
								{/if}
								{@render org(kill.victim, 'killmail-victim-org')}
							</span>

							<span class="flex min-w-0 flex-[2] items-center gap-1.5">
								<ClassBadge
									classId={kill.wormhole_class_id === null ? null : Number(kill.wormhole_class_id)}
									security={kill.security_status}
									class="shrink-0 text-[10px]"
								/>
								<Hint text={`${kill.system_name} · ${kill.region}`} clippedOnly focusable={false}>
									{#snippet child({ props })}
										<a
											class="min-w-0 truncate hover:underline"
											href={zkillboardSystemUrl(kill.solar_system_id)}
											data-testid="killmail-system"
											{...LINK}
											{...props}
										>
											{#if alias}<span class="font-medium">{alias}</span> ·
											{/if}{kill.system_name}
										</a>
									{/snippet}
								</Hint>
								<span
									class="hidden min-w-0 truncate text-[10px] text-muted-foreground/60 @min-[1000px]:inline"
									data-testid="killmail-region"
								>
									{kill.region}
								</span>
							</span>

							<!-- Who did it. The icon and the count are min-content and left-aligned, so
								     every row lines up on the icon rather than on a number whose width
								     depends on how many attackers there were. The column is a fixed width
								     at each size, so the names line up down the card and are cut inside it. -->
							<span
								class="flex min-w-0 shrink-0 items-center gap-1.5 @min-[620px]:w-40 @min-[760px]:w-56 @min-[1000px]:w-80 @min-[1300px]:w-[28rem]"
								data-testid="killmail-aggressor-block"
							>
								<Tooltip.Root>
									<Tooltip.Trigger class="flex shrink-0 items-center gap-1.5">
										{#if kill.final_blow.ship_type_id}
											<EveImage
												kind="type"
												id={kill.final_blow.ship_type_id}
												class="size-4 shrink-0 rounded"
											/>
										{/if}
										<span
											class={cn(
												'w-[3ch] shrink-0 text-left font-mono text-[10px] tabular-nums',
												crowdTone(kill),
											)}
											data-testid="killmail-attackers"
										>
											{kill.attacker_count}
										</span>
									</Tooltip.Trigger>
									<Tooltip.Content class="flex flex-col gap-0.5">
										<span>{crowdLabel(kill)}</span>
										{#if !kill.is_npc}
											<span class="text-muted-foreground">
												Final blow: {partyName(kill.final_blow)}
												{#if kill.final_blow.ship_name}({kill.final_blow.ship_name}){/if}
											</span>
											{#if partyOrg(kill.final_blow)}
												<span class="text-muted-foreground">{partyOrg(kill.final_blow)}</span>
											{/if}
										{/if}
									</Tooltip.Content>
								</Tooltip.Root>
								<!-- Only where the card is wide enough to say it without crowding. -->
								{#if kill.final_blow.ship_type_id && kill.final_blow.ship_name}
									<Hint text={kill.final_blow.ship_name} clippedOnly focusable={false}>
										{#snippet child({ props })}
											<a
												class="hidden min-w-0 truncate text-[10px] hover:underline @min-[1300px]:inline"
												href={zkillboardShipUrl(kill.final_blow.ship_type_id!)}
												data-testid="killmail-aggressor-ship"
												{...LINK}
												{...props}
											>
												{kill.final_blow.ship_name}
											</a>
										{/snippet}
									</Hint>
								{/if}
								{#if kill.final_blow.character_id && kill.final_blow.character_name}
									<Hint text={kill.final_blow.character_name} clippedOnly focusable={false}>
										{#snippet child({ props })}
											<a
												class="hidden min-w-0 shrink-[20] truncate text-[10px] text-muted-foreground hover:underline @min-[620px]:inline"
												href={zkillboardCharacterUrl(kill.final_blow.character_id!)}
												data-testid="killmail-aggressor"
												{...LINK}
												{...props}
											>
												{kill.final_blow.character_name}
											</a>
										{/snippet}
									</Hint>
								{:else}
									<span
										class="hidden min-w-0 truncate text-[10px] text-muted-foreground @min-[620px]:inline"
										data-testid="killmail-aggressor"
									>
										{kill.is_npc ? 'NPCs' : 'Unknown'}
									</span>
								{/if}
								<span class="hidden min-w-0 items-baseline @min-[760px]:flex">
									{@render org(kill.final_blow, 'killmail-aggressor-org')}
								</span>
							</span>

							<Hint text={'Open on zKillboard'}>
								{#snippet child({ props })}
									<a
										class={cn(
											'hidden w-14 shrink-0 text-right font-mono text-[10px] tabular-nums hover:underline @min-[380px]:inline',
											ISK_TONE[iskSeverity(kill.total_value)],
										)}
										href={zkillboardKillUrl(kill.id)}
										data-testid="killmail-value"
										{...LINK}
										{...props}
									>
										{formatIsk(kill.total_value) ?? '--'}
									</a>
								{/snippet}
							</Hint>

							<a
								class="hidden w-14 shrink-0 text-right font-mono text-[10px] whitespace-nowrap text-muted-foreground/60 hover:underline @min-[480px]:inline"
								href={zkillboardKillUrl(kill.id)}
								data-testid="killmail-age"
								{...LINK}
							>
								{timeAgo(kill.time, now)}
							</a>
							<SystemMenuButton name={kill.system_name} class="shrink-0" />
						</div>
					{/snippet}

					<SystemMenu system={systemOf(kill)}>{@render row()}</SystemMenu>
				{/each}
			</div>
		{/if}
	</MapPanelContent>
</MapPanel>
