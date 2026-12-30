<script lang="ts">
	// Holes critical or expired for over an hour: list them, and offer to sweep them all at once.
	import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';

	import type { StaleConnection } from '$lib/api/types/StaleConnection';
	import ClassBadge from '$lib/components/ClassBadge.svelte';
	import { Badge } from '$lib/components/ui/badge';
	import { Button } from '$lib/components/ui/button';
	import * as Popover from '$lib/components/ui/popover';
	import { timeAgo, timeAgoShort } from '$lib/format';
	import { ticking } from '$lib/now.svelte';
	import type { MapState } from '../../state/map-state.svelte';

	let { map }: { map: MapState } = $props();

	const canWrite = $derived(map.canWrite);
	const clock = ticking(60_000);

	/** One row, with its ends read off the map so a rename shows here too. */
	function describe(s: StaleConnection) {
		const connection = map.connections.byId.get(s.connection_id);
		// What an unmapped hole goes by on the canvas too.
		const scanned = map.signatures.all.find((sig) => sig.connection_id === s.connection_id);
		const end = (placementId: number | undefined, name: string | null) => {
			const node = placementId === undefined ? undefined : map.systems.byId.get(placementId);
			return {
				system: node?.kind === 'system' ? node : null,
				alias: node?.alias ?? null,
				name: name ?? scanned?.signature_id ?? 'Unmapped',
			};
		};
		return {
			from: end(connection?.from_system, s.from_name),
			to: end(connection?.to_system, s.to_name),
			status: connection?.time_status === 'expired' ? 'Expired' : 'Critical',
			mappedAt: connection?.created_at ?? null,
		};
	}
</script>

{#snippet end(e: ReturnType<typeof describe>['from'])}
	<span class="flex min-w-0 items-center gap-1.5">
		{#if e.system}
			<ClassBadge classId={e.system.wormhole_class_id} security={e.system.security_status} />
		{/if}
		{#if e.alias}
			<span class="truncate font-medium">{e.alias}</span>
		{/if}
		<span class="truncate {e.alias ? 'text-muted-foreground' : 'font-medium'}">{e.name}</span>
	</span>
{/snippet}

{#if map.connections.stale.length > 0}
	<Popover.Root>
		<Popover.Trigger>
			{#snippet child({ props })}
				<Badge
					{...props}
					variant="outline"
					class="cursor-pointer gap-1 border-red-600/40 text-red-500"
					data-testid="stale-badge"
				>
					<TriangleAlertIcon />
					{map.connections.stale.length} stale
				</Badge>
			{/snippet}
		</Popover.Trigger>
		<Popover.Content class="w-80 p-0" align="center">
			<div class="border-b border-border/50 px-3 py-2 text-xs">
				Critical or expired for over an hour, so probably long gone.
			</div>
			<ul class="max-h-64 overflow-y-auto py-1" data-testid="stale-list">
				{#each map.connections.stale as s (s.connection_id)}
					{@const row = describe(s)}
					<li class="px-3 py-1.5 text-xs">
						<div class="flex items-center gap-1.5">
							{@render end(row.from)}
							<span class="shrink-0 text-muted-foreground">to</span>
							{@render end(row.to)}
						</div>
						<div class="mt-0.5 text-muted-foreground tabular-nums" data-testid="stale-age">
							<span class="text-red-500">
								{row.status} for {timeAgoShort(s.critical_since, clock.current)}
							</span>
							{#if row.mappedAt}
								· mapped {timeAgo(row.mappedAt, clock.current)}
							{/if}
						</div>
					</li>
				{/each}
			</ul>
			{#if canWrite}
				<div class="border-t border-border/50 p-2">
					<Button
						variant="destructive"
						size="sm"
						class="w-full"
						data-testid="clean-stale"
						onclick={() => map.connections.cleanStale()}
					>
						Remove {map.connections.stale.length === 1 ? 'it' : 'them'}
					</Button>
				</div>
			{/if}
		</Popover.Content>
	</Popover.Root>
{/if}
