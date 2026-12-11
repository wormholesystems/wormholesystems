<script lang="ts">
	// How an alert with a starting point picks its route: the route planner's own choices,
	// kept on the alert because nobody is looking at a planner when it fires.
	import type { AlertRoute } from '$lib/api/types/AlertRoute';
	import {
		ROUTE_LIFETIMES,
		ROUTE_MASSES,
		ROUTE_PREFS,
		ROUTE_SIZES,
		type RouteOption,
	} from '$lib/routing/options';
	import { oneOf } from '$lib/lookup';
	import * as Select from '$lib/components/ui/select';
	import { Slider } from '$lib/components/ui/slider';
	import { Switch } from '$lib/components/ui/switch';

	let { route = $bindable() }: { route: AlertRoute } = $props();

	type Choice = 'preference' | 'allow_time_status' | 'allow_mass_status' | 'min_size';

	/** A select deals in strings; one that is not among the field's options changes nothing. */
	function choose<T extends string>(field: Choice, options: RouteOption<T>[], value: string) {
		const picked = oneOf(
			options.map((o) => o.value),
			value,
		);
		if (picked) route = { ...route, [field]: picked };
	}
</script>

{#snippet picker<T extends string>(
	label: string,
	field: Choice,
	options: RouteOption<T>[],
	current: T,
)}
	<div class="flex flex-col gap-1.5">
		<span class="text-sm font-medium">{label}</span>
		<Select.Root type="single" value={current} onValueChange={(v) => choose(field, options, v)}>
			<Select.Trigger class="w-full" data-testid="alert-route-{field}">
				{options.find((o) => o.value === current)?.label}
			</Select.Trigger>
			<Select.Content>
				<Select.Group>
					{#each options as option (option.value)}
						<Select.Item value={option.value} label={option.label}>
							<span class="flex flex-col">
								<span>{option.label}</span>
								<span class="text-xs text-muted-foreground">{option.hint}</span>
							</span>
						</Select.Item>
					{/each}
				</Select.Group>
			</Select.Content>
		</Select.Root>
	</div>
{/snippet}

<fieldset class="flex flex-col gap-3" data-testid="alert-route">
	<legend class="mb-1.5 text-sm font-medium">Route</legend>
	<p class="text-xs text-muted-foreground">
		Chosen like the route planner would. A route the alert would not take does not fire it, and the
		message names what is wrong with each wormhole on the way.
	</p>
	<div class="grid gap-3 sm:grid-cols-2">
		{@render picker('Preference', 'preference', ROUTE_PREFS, route.preference)}
		<div class="flex flex-col gap-1.5">
			<span class="text-sm font-medium">How hard to avoid, or seek, low security</span>
			<span class="flex h-9 items-center gap-3">
				<Slider
					type="single"
					min={0}
					max={100}
					step={5}
					value={route.security_penalty}
					disabled={route.preference === 'shorter'}
					aria-label="Security weight"
					class="flex-1"
					data-testid="alert-route-security-penalty"
					onValueChange={(v) => (route = { ...route, security_penalty: v })}
				/>
				<span class="w-10 text-right font-mono text-xs tabular-nums">
					{route.security_penalty}%
				</span>
			</span>
		</div>
		{@render picker(
			'Wormholes by lifetime',
			'allow_time_status',
			ROUTE_LIFETIMES,
			route.allow_time_status,
		)}
		{@render picker(
			'Wormholes by mass',
			'allow_mass_status',
			ROUTE_MASSES,
			route.allow_mass_status,
		)}
		{@render picker('Wormholes by size', 'min_size', ROUTE_SIZES, route.min_size)}
	</div>
	<label class="flex items-center justify-between gap-3 text-sm" for="alert-route-wormholes">
		<span class="flex flex-col">
			<span>Use chain connections</span>
			<span class="text-xs text-muted-foreground">
				Off counts stargate jumps only, from the starting point.
			</span>
		</span>
		<Switch
			id="alert-route-wormholes"
			checked={route.use_wormholes}
			aria-label="Use chain connections"
			data-testid="alert-route-wormholes"
			onCheckedChange={(v) => (route = { ...route, use_wormholes: v })}
		/>
	</label>
	<label class="flex items-center justify-between gap-3 text-sm" for="alert-route-evescout">
		<span class="flex flex-col">
			<span>Use EVE Scout connections</span>
			<span class="text-xs text-muted-foreground">
				The public Thera and Turnur holes. Scouted by hand, so they can be stale.
			</span>
		</span>
		<Switch
			id="alert-route-evescout"
			checked={route.use_evescout}
			aria-label="Use EVE Scout connections"
			data-testid="alert-route-evescout"
			onCheckedChange={(v) => (route = { ...route, use_evescout: v })}
		/>
	</label>
</fieldset>
