<script lang="ts">
	// Creating or editing one alert. The form changes shape with the kind: a killmail alert
	// asks whose kills, a proximity alert asks which system.
	import PlusIcon from '@lucide/svelte/icons/plus';
	import XIcon from '@lucide/svelte/icons/x';

	import type { AlertDelivery } from '$lib/api/types/AlertDelivery';
	import type { AlertKind } from '$lib/api/types/AlertKind';
	import type { AlertMention } from '$lib/api/types/AlertMention';
	import type { AlertRoute } from '$lib/api/types/AlertRoute';
	import type { JumpShip } from '$lib/api/types/JumpShip';
	import type { MapAlert } from '$lib/api/types/MapAlert';
	import type { MapWebhook } from '$lib/api/types/MapWebhook';
	import type { MapWebhookRole } from '$lib/api/types/MapWebhookRole';
	import type { Rule } from '$lib/api/types/Rule';
	import type { SaveAlert } from '$lib/api/types/SaveAlert';
	import type { Side } from '$lib/api/types/Side';
	import type { StructureEventKind } from '$lib/api/types/StructureEventKind';
	import type { Subject } from '$lib/api/types/Subject';
	import { defaultEvents, eventsOf } from '$lib/map/structures';
	import {
		ALERT_KINDS,
		ALERT_MENTIONS,
		DELIVERY_LABEL,
		JUMP_SHIPS,
		RULE_SIDES,
		RULE_SUBJECTS,
		isStructureKind,
		jumpRangeLy,
	} from '$lib/alerts/vocabulary';
	import {
		DEFAULT_ALERT_ROUTE,
		choosesRoute,
		isValidAlert,
		parseIds,
		toSaveAlert,
		type AlertDraft,
	} from './alert-form';
	import AlertRouteFields from './AlertRouteFields.svelte';
	import { systemResolver } from '$lib/resolve-cache.svelte';
	import { Button } from '$lib/components/ui/button';
	import { Input } from '$lib/components/ui/input';
	import * as Select from '$lib/components/ui/select';
	import SystemCombobox from '../../components/pickers/SystemCombobox.svelte';

	let {
		alert,
		webhooks,
		roles,
		onsave,
		oncancel,
	}: {
		alert: MapAlert | null;
		webhooks: MapWebhook[];
		roles: MapWebhookRole[];
		onsave: (body: SaveAlert) => void;
		oncancel: () => void;
	} = $props();

	// Seeded once on purpose: this is an editing buffer, and the parent remounts the form
	// (keyed on the alert) when you switch to a different one.
	/* svelte-ignore state_referenced_locally */
	const seed = alert;
	let name = $state(seed?.name ?? '');
	let kind = $state<AlertKind>(seed?.kind ?? 'killmail');
	let delivery = $state<AlertDelivery>(seed?.delivery ?? 'webhook');
	let webhookId = $state<number | null>(seed?.map_webhook_id ?? null);
	let mention = $state<AlertMention>(seed?.mention ?? 'none');
	let roleRef = $state<number | null>(seed?.map_webhook_role_id ?? null);
	let target = $state<number | null>(seed?.target_solar_system_id ?? null);
	let origin = $state<number | null>(seed?.origin_solar_system_id ?? null);
	let route = $state<AlertRoute>({ ...(seed?.route ?? DEFAULT_ALERT_ROUTE) });
	let maxJumps = $state(seed?.max_jumps ?? 5);
	let shipType = $state<JumpShip>(seed?.ship_type ?? 'dreadnought');
	let jdcLevel = $state(seed?.jdc_level ?? 5);
	let fuelDays = $state(seed?.fuel_days ?? 3);
	// One choice per alert kind, so switching the kind back and forth loses neither. A saved
	// alert that never chose shows the usual set ticked, which is what it has been doing.
	const seededEvents = (alertKind: 'structure_attack' | 'structure_fuel') =>
		seed?.kind === alertKind && seed.structure_events.length > 0
			? [...seed.structure_events]
			: defaultEvents(alertKind);
	let attackEvents = $state<StructureEventKind[]>(seededEvents('structure_attack'));
	let fuelEvents = $state<StructureEventKind[]>(seededEvents('structure_fuel'));
	const structureEvents = $derived(
		kind === 'structure_attack' ? attackEvents : kind === 'structure_fuel' ? fuelEvents : [],
	);
	const eventChoices = $derived(
		kind === 'structure_attack' || kind === 'structure_fuel' ? eventsOf(kind) : [],
	);

	function toggleEvent(event: StructureEventKind, on: boolean) {
		const next = on ? [...structureEvents, event] : structureEvents.filter((e) => e !== event);
		if (kind === 'structure_attack') attackEvents = next;
		else fuelEvents = next;
	}
	let filters = $state<Rule[]>(seed ? structuredClone($state.snapshot(seed.filters)) : []);
	let filterMatch = $state(seed?.filter_match ?? 'any');

	const range = $derived(jumpRangeLy(shipType, jdcLevel));
	// Only webhooks are set up here. The bot's deliveries come from /wh in Discord, so an
	// alert made there can keep its own or move to a webhook, never the other way.
	const DELIVERIES: { value: AlertDelivery; label: string }[] = [
		{ value: 'webhook', label: DELIVERY_LABEL.webhook },
		...(seed && seed.delivery !== 'webhook'
			? [{ value: seed.delivery, label: DELIVERY_LABEL[seed.delivery] }]
			: []),
	];
	// The creator mention is never offered here; a saved alert can still carry it. Who the
	// bot pings in a channel was allowed by Discord, so there it can be kept or dropped.
	const MENTIONS = $derived(
		delivery === 'discord_channel'
			? ALERT_MENTIONS.filter((m) => m.value === 'none' || m.value === seed?.mention)
			: ALERT_MENTIONS.filter((m) => m.value !== 'creator'),
	);
	const roleChoices = $derived(
		delivery === 'discord_channel'
			? roles.filter((r) => r.id === seed?.map_webhook_role_id)
			: roles,
	);

	// The picker wants a resolved system for its label; the alert only stores the id.
	const systems = systemResolver;
	$effect(() => {
		systems.ensure([target, origin].filter((id) => id !== null));
	});
	const targetSystem = $derived(target === null ? null : (systems.get(target) ?? null));
	const originSystem = $derived(origin === null ? null : (systems.get(origin) ?? null));

	function addRule() {
		filters = [...filters, { subject: 'alliance', side: 'either', mode: 'include', ids: [] }];
	}

	function removeRule(index: number) {
		filters = filters.filter((_, i) => i !== index);
	}

	function idsOf(rule: Rule): string {
		return rule.ids.join(', ');
	}

	function setIds(index: number, value: string) {
		const ids = parseIds(value);
		filters = filters.map((rule, i) => (i === index ? { ...rule, ids } : rule));
	}

	const draft = $derived<AlertDraft>({
		name,
		kind,
		delivery,
		webhookId,
		mention,
		roleRef,
		target,
		origin,
		route,
		maxJumps,
		shipType,
		jdcLevel,
		fuelDays,
		structureEvents,
		filters,
		filterMatch,
	});
	const valid = $derived(isValidAlert(draft));

	function submit() {
		onsave(toSaveAlert(draft));
	}
</script>

<div class="flex flex-col gap-4 border border-border bg-muted/20 p-4" data-testid="alert-form">
	<div class="flex flex-col gap-1.5">
		<label for="alert-name" class="text-sm font-medium">Name</label>
		<Input
			id="alert-name"
			bind:value={name}
			placeholder={isStructureKind(kind) ? 'Home defence' : 'Kills around home'}
			data-testid="alert-name"
		/>
	</div>

	<div class="flex flex-col gap-1.5">
		<span class="text-sm font-medium">What to watch for</span>
		<Select.Root type="single" bind:value={kind}>
			<Select.Trigger class="w-full" data-testid="alert-kind">
				{ALERT_KINDS.find((k) => k.value === kind)?.label}
			</Select.Trigger>
			<Select.Content>
				<Select.Group>
					{#each ALERT_KINDS as option (option.value)}
						<Select.Item value={option.value} label={option.label}>{option.label}</Select.Item>
					{/each}
				</Select.Group>
			</Select.Content>
		</Select.Root>
		<p class="text-xs text-muted-foreground">{ALERT_KINDS.find((k) => k.value === kind)?.blurb}</p>
	</div>

	{#if kind === 'proximity' || kind === 'jump_range'}
		<div class="flex flex-col gap-1.5">
			<span class="text-sm font-medium">System to watch</span>
			<SystemCombobox placeholder="Pick a system" value={target} onpick={(id) => (target = id)} />
			{#if targetSystem}
				<p class="text-xs text-muted-foreground">
					{targetSystem.name} · {targetSystem.region}
				</p>
			{/if}
		</div>
	{/if}

	{#if kind === 'proximity'}
		<div class="flex flex-col gap-1.5">
			<span class="text-sm font-medium">Starting point (optional)</span>
			<SystemCombobox
				placeholder="Anywhere on the chain"
				value={origin}
				onpick={(id) => (origin = id)}
			/>
			<p class="text-xs text-muted-foreground">
				{#if originSystem}
					{originSystem.name} · {originSystem.region}. Measured from here through the chain, and
					only when the way there changes.
				{:else}
					Measure from this system through the chain. Without one, each system added to the map is
					measured on its own.
				{/if}
			</p>
		</div>
	{/if}

	{#if kind === 'structure_fuel'}
		<div class="flex flex-col gap-1.5">
			<label for="alert-fuel-days" class="text-sm font-medium">Warn</label>
			<div class="flex items-center gap-2">
				<Input
					id="alert-fuel-days"
					type="number"
					min="1"
					max="30"
					class="w-24"
					value={fuelDays}
					oninput={(e) => (fuelDays = Number((e.currentTarget as HTMLInputElement).value))}
					data-testid="alert-fuel-days"
				/>
				<span class="text-sm text-muted-foreground">
					days before the fuel runs out, once per refuel
				</span>
			</div>
		</div>
	{/if}

	{#if isStructureKind(kind)}
		<!-- Nothing to measure: whose structures it watches is each member's own switch. -->
		<fieldset class="flex flex-col gap-1.5" data-testid="alert-structure-events">
			<legend class="mb-1.5 text-sm font-medium">
				{kind === 'structure_fuel' ? 'Also tell me when' : 'Tell me when'}
			</legend>
			<div class="grid gap-x-6 gap-y-1.5 sm:grid-cols-2">
				{#each eventChoices as choice (choice.kind)}
					<label class="flex items-center gap-2 text-sm" for="alert-event-{choice.kind}">
						<input
							id="alert-event-{choice.kind}"
							type="checkbox"
							class="size-4 accent-primary"
							checked={structureEvents.includes(choice.kind)}
							onchange={(e) => toggleEvent(choice.kind, e.currentTarget.checked)}
							data-testid="alert-event-{choice.kind}"
						/>
						{choice.label}
					</label>
				{/each}
			</div>
			{#if kind === 'structure_attack' && structureEvents.length === 0}
				<p class="text-xs text-amber-500">Tick at least one, or the alert never speaks.</p>
			{/if}
		</fieldset>
	{:else if kind === 'jump_range'}
		<div class="flex flex-col gap-1.5">
			<span class="text-sm font-medium">In range of</span>
			<div class="flex flex-wrap items-center gap-2">
				<Select.Root type="single" bind:value={shipType}>
					<Select.Trigger class="w-48" data-testid="alert-ship">
						{JUMP_SHIPS.find((s) => s.value === shipType)?.label}
					</Select.Trigger>
					<Select.Content>
						<Select.Group>
							{#each JUMP_SHIPS as option (option.value)}
								<Select.Item value={option.value} label={option.label}>{option.label}</Select.Item>
							{/each}
						</Select.Group>
					</Select.Content>
				</Select.Root>
				<span class="text-sm text-muted-foreground">at JDC</span>
				<Input
					type="number"
					min="0"
					max="5"
					class="w-20"
					value={jdcLevel}
					oninput={(e) => (jdcLevel = Number((e.currentTarget as HTMLInputElement).value))}
					data-testid="alert-jdc"
				/>
				<span class="text-sm text-muted-foreground" data-testid="alert-range">
					= {range} ly
				</span>
			</div>
		</div>
	{:else}
		<div class="flex flex-col gap-1.5">
			<label for="alert-jumps" class="text-sm font-medium">Within</label>
			<div class="flex items-center gap-2">
				<Input
					id="alert-jumps"
					type="number"
					min="0"
					max="30"
					class="w-24"
					value={maxJumps}
					oninput={(e) => (maxJumps = Number((e.currentTarget as HTMLInputElement).value))}
					data-testid="alert-jumps"
				/>
				<span class="text-sm text-muted-foreground">
					gate jumps of {kind === 'proximity' && origin !== null
						? 'the starting point'
						: 'the chain'}, counting wormholes as free
				</span>
			</div>
		</div>
	{/if}

	{#if choosesRoute({ kind, origin })}
		<AlertRouteFields bind:route />
	{/if}

	{#if kind === 'killmail'}
		<div class="flex flex-col gap-2">
			<div class="flex items-center justify-between">
				<span class="text-sm font-medium">Filters</span>
				<Button variant="outline" size="sm" onclick={addRule} data-testid="alert-add-filter">
					<PlusIcon data-icon="inline-start" />
					Add rule
				</Button>
			</div>
			{#if filters.length === 0}
				<p class="text-xs text-muted-foreground">
					No rules: every kill within range is worth a message.
				</p>
			{:else}
				<div class="flex items-center gap-2 text-xs text-muted-foreground">
					<span>Fire when</span>
					<Select.Root type="single" bind:value={filterMatch}>
						<Select.Trigger class="h-7 w-28" data-testid="alert-filter-match">
							{filterMatch === 'all' ? 'all rules' : 'any rule'}
						</Select.Trigger>
						<Select.Content>
							<Select.Group>
								<Select.Item value="any" label="any rule">any rule</Select.Item>
								<Select.Item value="all" label="all rules">all rules</Select.Item>
							</Select.Group>
						</Select.Content>
					</Select.Root>
					<span>matches. An exclusion always wins.</span>
				</div>
			{/if}

			{#each filters as rule, index (index)}
				<div class="flex flex-wrap items-center gap-2" data-testid="alert-filter">
					<Select.Root
						type="single"
						value={rule.mode}
						onValueChange={(value) =>
							(filters = filters.map((r, i) =>
								i === index ? { ...r, mode: value as Rule['mode'] } : r,
							))}
					>
						<Select.Trigger class="h-8 w-28">{rule.mode}</Select.Trigger>
						<Select.Content>
							<Select.Group>
								<Select.Item value="include" label="include">include</Select.Item>
								<Select.Item value="exclude" label="exclude">exclude</Select.Item>
							</Select.Group>
						</Select.Content>
					</Select.Root>
					<Select.Root
						type="single"
						value={rule.subject}
						onValueChange={(value) =>
							(filters = filters.map((r, i) =>
								i === index ? { ...r, subject: value as Subject } : r,
							))}
					>
						<Select.Trigger class="h-8 w-36">
							{RULE_SUBJECTS.find((s) => s.value === rule.subject)?.label}
						</Select.Trigger>
						<Select.Content>
							<Select.Group>
								{#each RULE_SUBJECTS as option (option.value)}
									<Select.Item value={option.value} label={option.label}>{option.label}</Select.Item
									>
								{/each}
							</Select.Group>
						</Select.Content>
					</Select.Root>
					<Select.Root
						type="single"
						value={rule.side}
						onValueChange={(value) =>
							(filters = filters.map((r, i) => (i === index ? { ...r, side: value as Side } : r)))}
					>
						<Select.Trigger class="h-8 w-32">
							{RULE_SIDES.find((s) => s.value === rule.side)?.label}
						</Select.Trigger>
						<Select.Content>
							<Select.Group>
								{#each RULE_SIDES as option (option.value)}
									<Select.Item value={option.value} label={option.label}>{option.label}</Select.Item
									>
								{/each}
							</Select.Group>
						</Select.Content>
					</Select.Root>
					<Input
						class="h-8 min-w-40 flex-1"
						placeholder="EVE ids, comma separated"
						value={idsOf(rule)}
						oninput={(e) => setIds(index, (e.currentTarget as HTMLInputElement).value)}
						data-testid="alert-filter-ids"
					/>
					<Button
						variant="ghost"
						size="icon"
						class="size-8"
						aria-label="Remove rule"
						onclick={() => removeRule(index)}
					>
						<XIcon />
					</Button>
				</div>
			{/each}
		</div>
	{/if}

	<div class="flex flex-col gap-1.5">
		<span class="text-sm font-medium">Where it goes</span>
		<Select.Root type="single" bind:value={delivery}>
			<Select.Trigger class="w-full" data-testid="alert-delivery">
				{DELIVERIES.find((d) => d.value === delivery)?.label}
			</Select.Trigger>
			<Select.Content>
				<Select.Group>
					{#each DELIVERIES as option (option.value)}
						<Select.Item value={option.value} label={option.label}>{option.label}</Select.Item>
					{/each}
				</Select.Group>
			</Select.Content>
		</Select.Root>
		{#if delivery === 'webhook'}
			{#if webhooks.length === 0}
				<p class="text-xs text-amber-500" data-testid="alert-no-destinations">
					No destinations registered yet. Add one below first.
				</p>
			{:else}
				<Select.Root
					type="single"
					value={webhookId === null ? '' : String(webhookId)}
					onValueChange={(value) => (webhookId = value ? Number(value) : null)}
				>
					<Select.Trigger class="w-full" data-testid="alert-destination">
						{webhooks.find((w) => w.id === webhookId)?.name ?? 'Pick a destination'}
					</Select.Trigger>
					<Select.Content>
						<Select.Group>
							{#each webhooks as webhook (webhook.id)}
								<Select.Item value={String(webhook.id)} label={webhook.name}>
									{webhook.name}
								</Select.Item>
							{/each}
						</Select.Group>
					</Select.Content>
				</Select.Root>
			{/if}
		{/if}
	</div>

	<div class="flex flex-col gap-1.5">
		<span class="text-sm font-medium">Ping</span>
		<div class="flex gap-2">
			<Select.Root type="single" bind:value={mention}>
				<Select.Trigger class="w-48" data-testid="alert-mention">
					{MENTIONS.find((m) => m.value === mention)?.label}
				</Select.Trigger>
				<Select.Content>
					<Select.Group>
						{#each MENTIONS as option (option.value)}
							<Select.Item value={option.value} label={option.label}>{option.label}</Select.Item>
						{/each}
					</Select.Group>
				</Select.Content>
			</Select.Root>
			{#if mention === 'role'}
				{#if roleChoices.length === 0}
					<p class="self-center text-xs text-amber-500">No roles registered yet.</p>
				{:else}
					<Select.Root
						type="single"
						value={roleRef === null ? '' : String(roleRef)}
						onValueChange={(value) => (roleRef = value ? Number(value) : null)}
					>
						<Select.Trigger class="flex-1" data-testid="alert-role">
							{roleChoices.find((r) => r.id === roleRef)?.name ?? 'Pick a role'}
						</Select.Trigger>
						<Select.Content>
							<Select.Group>
								{#each roleChoices as role (role.id)}
									<Select.Item value={String(role.id)} label={role.name}>{role.name}</Select.Item>
								{/each}
							</Select.Group>
						</Select.Content>
					</Select.Root>
				{/if}
			{/if}
		</div>
	</div>

	<div class="flex justify-end gap-2">
		<Button variant="outline" size="sm" onclick={oncancel}>Cancel</Button>
		<Button size="sm" disabled={!valid} onclick={submit} data-testid="alert-save">
			{alert ? 'Save' : 'Create alert'}
		</Button>
	</div>
</div>
