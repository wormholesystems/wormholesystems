-- What a map knows about a solar system, whichever tabs draw it.
--
-- `map_solar_system_details` held a system's intel (status, occupier, notes) once per tab,
-- and every write was copied to the other tabs so they agreed. That is one fact stored
-- several times. It moves to the map itself: one row per map and solar system, looked up
-- through `map_root`, as the settings, the watchlist and the ignore list already are.
--
-- The row is the lasting half of a system on a map. The placement (`map_solar_systems`)
-- is only the node a tab draws, and comes and goes.

create table map_systems (
    id              bigint generated always as identity primary key,
    -- The map, never a tab of it.
    map_id          bigint not null references maps (id) on delete cascade,
    solar_system_id bigint not null references solar_systems (id),
    status          system_status not null default 'unknown',
    occupying_group text,
    notes           text,
    updated_at      timestamptz not null default now(),

    unique (map_id, solar_system_id)
);

-- The tabs were kept in agreement, so their rows are copies; where they are not, the one
-- written last is what people saw last.
insert into map_systems (map_id, solar_system_id, status, occupying_group, notes, updated_at)
select distinct on (map_root(d.map_id), d.solar_system_id)
       map_root(d.map_id), d.solar_system_id, d.status, d.occupying_group, d.notes, d.updated_at
from map_solar_system_details d
order by map_root(d.map_id), d.solar_system_id, d.updated_at desc, d.id desc;

drop table map_solar_system_details;

-- A row on a tab would never be read.
create function map_systems_on_the_map() returns trigger language plpgsql as $$
begin
    if exists (select 1 from maps where id = new.map_id and parent_id is not null) then
        raise exception 'map_systems rows belong to the map, not to a tab of it';
    end if;
    return new;
end;
$$;

create trigger map_systems_on_the_map
    before insert or update of map_id on map_systems
    for each row execute function map_systems_on_the_map();
