-- When a signature was last known to be there. `updated_at` used to say that as well as
-- when it was last edited: a paste moved it for every row it named to keep live sites from
-- expiring, so a site nobody had changed read as edited just now. A paste now moves
-- `seen_at` and leaves `updated_at` to real changes.

alter table signatures add column seen_at timestamptz not null default now();
alter table removed_signatures add column seen_at timestamptz not null default now();

-- Neither names a field the author stamp watches, so nobody becomes an editor here.
update signatures set seen_at = updated_at;
update removed_signatures set seen_at = updated_at;

-- Whoever edits a signature has seen it.
create function signatures_seen_on_edit() returns trigger language plpgsql as $$
begin
    new.seen_at := greatest(new.seen_at, new.updated_at);
    return new;
end $$;

create trigger signatures_seen_on_edit before update on signatures
    for each row when (new.updated_at is distinct from old.updated_at)
    execute function signatures_seen_on_edit();

create or replace function signatures_set_aside(ids bigint[]) returns void
language plpgsql as $$
begin
    delete from removed_signatures r
    using signatures s
    where s.id = any(ids)
      and r.map_id = s.map_id and r.solar_system_id = s.solar_system_id
      and r.signature_id = s.signature_id;
    insert into removed_signatures
        (id, map_id, solar_system_id, signature_id, "group", signature_type_id, name,
         wormhole_id, created_at, updated_at, seen_at, created_by, updated_by)
    select s.id, s.map_id, s.solar_system_id, s.signature_id, s."group",
           s.signature_type_id, s.name, s.wormhole_id, s.created_at, s.updated_at,
           s.seen_at, s.created_by, s.updated_by
    from signatures s
    where s.id = any(ids);
    delete from signatures where id = any(ids);
end $$;

create or replace view tab_signatures as
    select s.id, t.id as map_id, s.solar_system_id, s.signature_id, s."group",
           s.signature_type_id, s.name, w.size, w.mass_status, w.time_status,
           w.time_status_updated_at, c.id as connection_id, s.wormhole_id, s.created_at,
           greatest(s.updated_at, w.updated_at) as updated_at, s.created_by, s.updated_by,
           s.seen_at
    from signatures s
    join maps t on coalesce(t.parent_id, t.id) = s.map_id
    left join wormholes w on w.id = s.wormhole_id
    left join map_connections c on c.wormhole_id = s.wormhole_id and c.map_id = t.id;
