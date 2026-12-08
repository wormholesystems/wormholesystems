<script lang="ts">
	// Route-calculation settings, stored per user per map.
	import { toast } from 'svelte-sonner';

	import { invalidateAll } from '$app/navigation';
	import { page } from '$app/state';
	import { api, errorMessage } from '$lib/api/client';
	import SlidersHorizontalIcon from '@lucide/svelte/icons/sliders-horizontal';
	import { Slider } from '$lib/components/ui/slider';

	import * as Popover from '$lib/components/ui/popover';
	import * as Select from '$lib/components/ui/select';
	import { Switch } from '$lib/components/ui/switch';
	import {
		ROUTE_LIFETIMES,
		ROUTE_MASSES,
		ROUTE_PREFS,
		ROUTE_SIZES,
		routeChoicePatch,
		type RouteChoiceField,
		type RouteOption,
	} from '$lib/routing/options';
	import type { MapState } from '../../../state/map-state.svelte';
	import Hint from '$lib/components/Hint.svelte';

	let { map }: { map: MapState } = $props();

	const settings = $derived(map.userSettings);
	const preference = $derived(settings?.route_preference ?? 'shorter');

	const short = <T,>(o: RouteOption<T>) => ({
		value: o.value,
		label: o.shortLabel,
		hint: o.shortHint,
	});
	const PREFS = ROUTE_PREFS.map(short);
	const LIFETIMES = ROUTE_LIFETIMES.map(short);
	const MASSES = ROUTE_MASSES.map(short);
	const SIZES = ROUTE_SIZES.map(short);

	let savingPreviews = $state(false);
	async function setRoutePreviews(on: boolean) {
		savingPreviews = true;
		try {
			await api.updatePreferences({ route_previews: on });
			// The layout loads the preferences with every page, so that is what gets refreshed.
			await invalidateAll();
		} catch (err) {
			toast.error(errorMessage(err));
		} finally {
			savingPreviews = false;
		}
	}

	function choose(field: RouteChoiceField, value: string) {
		const patch = routeChoicePatch(field, value);
		if (patch) map.patchUserSettings(patch);
	}
</script>

{#snippet options(
	title: string,
	items: { value: string; label: string; hint: string }[],
	current: string,
	key: RouteChoiceField,
)}
	<div class="flex flex-col gap-1">
		<span class="text-[10px] font-medium tracking-wider text-muted-foreground uppercase">
			{title}
		</span>
		<Select.Root type="single" value={current} onValueChange={(v) => choose(key, v)}>
			<Select.Trigger class="h-7 w-full text-xs" data-testid="setting-{key}">
				{items.find((i) => i.value === current)?.label}
			</Select.Trigger>
			<Select.Content>
				<Select.Group>
					{#each items as item (item.value)}
						<Select.Item value={item.value} class="text-xs" label={item.label}>
							<span class="flex w-full items-center justify-between gap-3">
								{item.label}
								<span class="text-xs text-muted-foreground">{item.hint}</span>
							</span>
						</Select.Item>
					{/each}
				</Select.Group>
			</Select.Content>
		</Select.Root>
	</div>
{/snippet}

<Popover.Root>
	<Hint text={'Route settings'}>
		{#snippet child({ props })}
			<Popover.Trigger
				class="text-muted-foreground transition-colors hover:text-foreground"
				{...props}
				aria-label="Route settings"
				data-testid="route-settings"
			>
				<SlidersHorizontalIcon class="size-3.5" />
			</Popover.Trigger>
		{/snippet}
	</Hint>
	<Popover.Content class="flex w-72 flex-col gap-3 p-3" align="end">
		{@render options('Route Preference', PREFS, preference, 'route_preference')}
		{#if preference !== 'shorter'}
			<div class="flex flex-col gap-1">
				<span class="text-[10px] font-medium tracking-wider text-muted-foreground uppercase">
					Security Penalty: {settings?.security_penalty ?? 50}%
				</span>
				<Slider
					type="single"
					min={0}
					max={100}
					step={5}
					value={settings?.security_penalty ?? 50}
					aria-label="Security penalty"
					onValueCommit={(v) => map.patchUserSettings({ security_penalty: v })}
				/>
			</div>
		{/if}
		{@render options(
			'Wormhole Lifetime',
			LIFETIMES,
			settings?.route_allow_time_status ?? 'critical',
			'route_allow_time_status',
		)}
		{@render options(
			'Wormhole Mass',
			MASSES,
			settings?.route_allow_mass_status ?? 'reduced',
			'route_allow_mass_status',
		)}
		{@render options('Wormhole Size', SIZES, settings?.route_min_size ?? 'small', 'route_min_size')}
		<label class="flex items-center justify-between gap-2 text-xs">
			Use chain connections
			<Switch
				checked={settings?.route_use_wormholes ?? true}
				onCheckedChange={(v) => map.patchUserSettings({ route_use_wormholes: v })}
				data-testid="setting-wormholes"
			/>
		</label>
		<label class="flex items-center justify-between gap-2 text-xs">
			Use EVE Scout
			<Switch
				checked={settings?.route_use_evescout ?? false}
				onCheckedChange={(v) => map.patchUserSettings({ route_use_evescout: v })}
				data-testid="setting-evescout"
			/>
		</label>
		<!-- The account's, not this map's like the rest: it is about how lists look, and is
		     the same switch as on the display settings page. -->
		<label class="flex items-center justify-between gap-2 border-t border-border/50 pt-3 text-xs">
			Show routes in lists
			<Switch
				checked={page.data.preferences?.route_previews ?? true}
				disabled={savingPreviews}
				onCheckedChange={setRoutePreviews}
				data-testid="setting-route-previews"
			/>
		</label>
	</Popover.Content>
</Popover.Root>
