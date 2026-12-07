-- What a removal took, kept for a while.
--
-- Taking a system off a map used to delete its signatures and edges for good; only undo
-- brought them back, and only until something else was done. People roll out of a chain
-- and back into it: now the rows a removal takes are moved here instead, where a restore
-- can find them, and a sweep deletes them once they are too old to be true.
--
-- They are moved rather than flagged so the live tables only ever hold live rows, and no
-- read has to remember a filter. A system that comes back comes back empty; what was
-- there is an offer.
--
-- Nodes and edges are a tab's, signatures the map's, as their live tables are. Only a node
-- going sets anything aside: a signature deleted by hand, or a connection removed on its
-- own (a rolled hole), is gone.

create table removed_nodes (
    -- The node's own id, so a restore puts it back under it.
    id              bigint primary key,
    map_id          bigint not null references maps (id) on delete cascade,
    solar_system_id bigint not null references solar_systems (id),
    position_x      double precision not null,
    position_y      double precision not null,
    alias           text,
    is_home         boolean not null,
    rallied_at      timestamptz,
    is_pinned       boolean not null,
    created_at      timestamptz not null,
    removed_at      timestamptz not null default now(),

    unique (map_id, solar_system_id)
);

create table removed_connections (
    id                   bigint primary key,
    map_id               bigint not null references maps (id) on delete cascade,
    -- The ends by solar system: the nodes they were drawn between may be gone for good,
    -- and a restore draws the edge between whichever nodes show those systems then.
    from_solar_system_id bigint not null references solar_systems (id),
    to_solar_system_id   bigint not null references solar_systems (id),
    type                 connection_type not null,
    -- Kept alive by this row, so a restored edge is the same hole with what was known.
    wormhole_id          bigint references wormholes (id) on delete cascade,
    created_at           timestamptz not null,
    -- One per removal: the transaction that did it.
    removal_id           bigint not null,
    removed_at           timestamptz not null default now()
);
create index removed_connections_map on removed_connections (map_id);
create index removed_connections_wormhole on removed_connections (wormhole_id)
    where wormhole_id is not null;

create table removed_signatures (
    id                bigint primary key,
    -- The map, never a tab of it.
    map_id            bigint not null references maps (id) on delete cascade,
    solar_system_id   bigint not null references solar_systems (id),
    signature_id      text not null,
    "group"           signature_group not null,
    signature_type_id bigint references signature_types (id),
    name              text,
    wormhole_id       bigint references wormholes (id) on delete cascade,
    created_at        timestamptz not null,
    updated_at        timestamptz not null,
    removed_at        timestamptz not null default now(),

    unique (map_id, solar_system_id, signature_id)
);
create index removed_signatures_wormhole on removed_signatures (wormhole_id)
    where wormhole_id is not null;

-- A hole is kept while anything live or set aside still points at it.
create or replace function wormhole_release(hole bigint) returns void language sql as $$
    delete from wormholes w
    where w.id = hole
      and not exists (select 1 from signatures s where s.wormhole_id = w.id)
      and not exists (select 1 from map_connections c where c.wormhole_id = w.id)
      and not exists (select 1 from removed_signatures s where s.wormhole_id = w.id)
      and not exists (select 1 from removed_connections c where c.wormhole_id = w.id)
$$;

create trigger removed_signatures_after_delete after delete on removed_signatures
    for each row when (old.wormhole_id is not null)
    execute function wormhole_release_old();
create trigger removed_connections_after_delete after delete on removed_connections
    for each row when (old.wormhole_id is not null)
    execute function wormhole_release_old();

-- Move these signatures aside. One that was set aside before under the same scanner id
-- is older news and makes way.
create function signatures_set_aside(ids bigint[]) returns void
language plpgsql as $$
begin
    delete from removed_signatures r
    using signatures s
    where s.id = any(ids)
      and r.map_id = s.map_id and r.solar_system_id = s.solar_system_id
      and r.signature_id = s.signature_id;
    insert into removed_signatures
        (id, map_id, solar_system_id, signature_id, "group", signature_type_id, name,
         wormhole_id, created_at, updated_at)
    select s.id, s.map_id, s.solar_system_id, s.signature_id, s."group",
           s.signature_type_id, s.name, s.wormhole_id, s.created_at, s.updated_at
    from signatures s
    where s.id = any(ids);
    delete from signatures where id = any(ids);
end $$;

-- Copy these edges aside, those that lead to a system: a ghost's is raised again from its
-- signature. The rows themselves go with the node, or by the caller's own delete.
create function connections_set_aside(ids bigint[]) returns void language sql as $$
    insert into removed_connections
        (id, map_id, from_solar_system_id, to_solar_system_id, type, wormhole_id,
         created_at, removal_id)
    select c.id, c.map_id, f.solar_system_id, t.solar_system_id, c.type, c.wormhole_id,
           c.created_at, txid_current()
    from map_connections c
    join map_solar_systems f on f.id = c.from_system
    join map_solar_systems t on t.id = c.to_system
    where c.id = any(ids)
      and f.solar_system_id is not null and t.solar_system_id is not null
    on conflict (id) do nothing
$$;

-- A node that goes takes aside, before the foreign keys cascade: itself, the edges at it
-- that lead to a system, the signatures at both ends of the holes those edges were, and
-- the signatures of its own system. Signatures are the map's, so they only go when no
-- other tab still draws the hole, or the system.
--
-- A ghost has nothing worth keeping: it is raised again from its signature. And when the
-- tab or the whole map is going, so is everything, and nothing is kept.
create function map_solar_systems_set_aside() returns trigger language plpgsql as $$
declare
    root bigint := map_root(old.map_id);
begin
    -- No root: the tab's own row is gone already, and this is its cascade.
    if old.solar_system_id is null or root is null then
        return old;
    end if;

    delete from removed_nodes
    where map_id = old.map_id and solar_system_id = old.solar_system_id;
    insert into removed_nodes
        (id, map_id, solar_system_id, position_x, position_y, alias, is_home, rallied_at,
         is_pinned, created_at)
    values
        (old.id, old.map_id, old.solar_system_id, old.position_x, old.position_y,
         old.alias, old.is_home, old.rallied_at, old.is_pinned, old.created_at);

    -- Edges set aside by an earlier removal of this system are older news.
    delete from removed_connections r
    where r.map_id = old.map_id and r.removal_id <> txid_current()
      and old.solar_system_id in (r.from_solar_system_id, r.to_solar_system_id);
    perform connections_set_aside(array(
        select c.id from map_connections c
        where c.map_id = old.map_id and old.id in (c.from_system, c.to_system)));

    perform signatures_set_aside(
        array(
            select s.id from signatures s
            where s.map_id = root
              and ((s.wormhole_id in (
                        select c.wormhole_id from map_connections c
                        where c.map_id = old.map_id
                          and old.id in (c.from_system, c.to_system))
                    and not exists (
                        select 1 from map_connections o
                        where o.wormhole_id = s.wormhole_id and o.map_id <> old.map_id))
                   or (s.solar_system_id = old.solar_system_id
                       and not exists (
                           select 1 from map_solar_systems o
                           join maps m on m.id = o.map_id
                           where coalesce(m.parent_id, m.id) = root
                             and o.solar_system_id = old.solar_system_id
                             and o.id <> old.id)))
        )
    );
    return old;
end $$;

create trigger map_solar_systems_set_aside before delete on map_solar_systems
    for each row execute function map_solar_systems_set_aside();
