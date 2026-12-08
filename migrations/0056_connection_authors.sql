-- Who drew a connection and who last changed it, stamped the way a signature's are
-- (0055).

alter table map_connections
    add column created_by bigint references characters (id) on delete set null,
    add column updated_by bigint references characters (id) on delete set null;
alter table removed_connections
    add column created_by bigint references characters (id) on delete set null,
    add column updated_by bigint references characters (id) on delete set null;

-- As for a signature: an edge put back as it was keeps whoever drew it.
create function map_connections_stamp_author() returns trigger language plpgsql as $$
begin
    if tg_op = 'INSERT' then
        if new.created_at = now() then
            new.created_by := coalesce(new.created_by, acting_character());
        end if;
        new.updated_by := coalesce(new.updated_by, acting_character());
    elsif (new.from_system, new.to_system, new.type, new.wormhole_id)
          is distinct from (old.from_system, old.to_system, old.type, old.wormhole_id)
    then
        new.updated_by := acting_character();
    end if;
    return new;
end $$;

create trigger map_connections_stamp_author_insert before insert on map_connections
    for each row execute function map_connections_stamp_author();
create trigger map_connections_stamp_author_update before update on map_connections
    for each row execute function map_connections_stamp_author();

-- The hole's state shows on its edges as it does on its signatures.
create or replace function wormholes_stamp_signatures() returns trigger language plpgsql as $$
begin
    update signatures set updated_by = acting_character()
    where wormhole_id = new.id and updated_by is distinct from acting_character();
    update map_connections set updated_by = acting_character()
    where wormhole_id = new.id and updated_by is distinct from acting_character();
    return null;
end $$;

-- Whether the mass is kept out of the books is the hole's too, and only an edge shows it.
drop trigger wormholes_stamp_signatures on wormholes;
create trigger wormholes_stamp_signatures after update on wormholes
    for each row
    when ((new.mass_status, new.time_status, new.size, new.preserve_mass)
              is distinct from (old.mass_status, old.time_status, old.size, old.preserve_mass)
          and acting_character() is not null)
    execute function wormholes_stamp_signatures();

create or replace function connections_set_aside(ids bigint[]) returns void language sql as $$
    insert into removed_connections
        (id, map_id, from_solar_system_id, to_solar_system_id, type, wormhole_id,
         created_at, removal_id, created_by, updated_by)
    select c.id, c.map_id, f.solar_system_id, t.solar_system_id, c.type, c.wormhole_id,
           c.created_at, txid_current(), c.created_by, c.updated_by
    from map_connections c
    join map_solar_systems f on f.id = c.from_system
    join map_solar_systems t on t.id = c.to_system
    where c.id = any(ids)
      and f.solar_system_id is not null and t.solar_system_id is not null
    on conflict (id) do nothing
$$;

create or replace view tab_connections as
    select c.id, c.map_id, c.from_system, c.to_system, c.type, w.mass_status,
           w.time_status, w.size, w.time_status_updated_at,
           coalesce(w.preserve_mass, false) as preserve_mass, c.wormhole_id, c.created_at,
           greatest(c.updated_at, w.updated_at) as updated_at, c.created_by, c.updated_by
    from map_connections c
    left join wormholes w on w.id = c.wormhole_id;

-- What the history still knows, as for signatures.
alter table map_connections disable trigger map_connections_stamp_author_update;
update map_connections c
set created_by = e.character_id, updated_by = e.character_id
from map_events e
where e.created_at = c.created_at
  and e.map_id = c.map_id
  and e.character_id is not null
  and exists (select 1 from characters ch where ch.id = e.character_id);
alter table map_connections enable trigger map_connections_stamp_author_update;
