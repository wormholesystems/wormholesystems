-- One row per wormhole.
--
-- A hole's mass, lifetime and size were stored on its connection and again on each
-- signature linked to it, and triggers (0007, 0019) copied every change between them. Now
-- they are stored once, in `wormholes`, and the signature at either end and the edge drawn
-- for it all point at that row. There is nothing left to keep in step.
--
-- Signatures move to the map at the same time. They hung off a tab's placement, so a
-- system drawn on two tabs had its scans twice and a system drawn on none could have
-- none. A scan is a fact about the system, not about a canvas: it now hangs off
-- `map_systems`, the map's lasting row for the system, and every tab that draws the
-- system shows the same list. Nodes and edges stay each tab's own, so one hole may have
-- one edge per tab.

drop trigger map_sig_sync on signatures;
drop trigger map_conn_sync on map_connections;
drop trigger signatures_stamp_time_status on signatures;
drop trigger map_connections_stamp_time_status on map_connections;
drop function map_sig_sync();
drop function map_conn_sync();
drop function map_sync_merge(bigint);
drop function map_sync_propagate(bigint, mass_status, time_status, wormhole_size);
drop function map_locked_size(bigint);
drop function map_stamp_time_status();

create table wormholes (
    id                     bigint generated always as identity primary key,
    -- The map, never a tab of it.
    map_id                 bigint not null references maps (id) on delete cascade,
    mass_status            mass_status,
    time_status            time_status,
    size                   wormhole_size,
    -- When the lifetime last changed, for "EOL since" ages. Stamped by trigger.
    time_status_updated_at timestamptz,
    preserve_mass          boolean not null default false,
    created_at             timestamptz not null default now(),
    updated_at             timestamptz not null default now(),
    -- Only for the copy below.
    of_connection          bigint,
    of_signature           bigint
);
create index wormholes_map on wormholes (map_id);

-- A hole for every wormhole edge, which its linked signatures share.
insert into wormholes
    (map_id, mass_status, time_status, size, time_status_updated_at, preserve_mass,
     created_at, updated_at, of_connection)
select map_root(c.map_id), c.mass_status, c.time_status, c.size, c.time_status_updated_at,
       c.preserve_mass, c.created_at, c.updated_at, c.id
from map_connections c
where c.type = 'wormhole';

alter table map_connections
    add column wormhole_id bigint references wormholes (id) on delete cascade;
update map_connections c set wormhole_id = w.id from wormholes w where w.of_connection = c.id;

alter table signatures
    add column wormhole_id bigint references wormholes (id) on delete cascade;
update signatures s set wormhole_id = c.wormhole_id
from map_connections c
where c.id = s.connection_id and s."group" = 'wormhole';

-- And one for every wormhole scanned but not linked, with what the scan knew.
insert into wormholes
    (map_id, mass_status, time_status, size, time_status_updated_at, created_at, updated_at,
     of_signature)
select map_root(s.map_id), s.mass_status, s.time_status, s.size, s.time_status_updated_at,
       s.created_at, s.updated_at, s.id
from signatures s
where s."group" = 'wormhole' and s.wormhole_id is null;
update signatures s set wormhole_id = w.id from wormholes w where w.of_signature = s.id;

alter table wormholes drop column of_connection, drop column of_signature;

-- The paste time is the system's, not a node's: the latest any tab saw.
alter table map_systems add column signatures_pasted_at timestamptz;
insert into map_systems (map_id, solar_system_id, signatures_pasted_at)
select map_root(p.map_id), p.solar_system_id, max(p.signatures_pasted_at)
from map_solar_systems p
where p.solar_system_id is not null and p.signatures_pasted_at is not null
group by 1, 2
on conflict (map_id, solar_system_id)
    do update set signatures_pasted_at = excluded.signatures_pasted_at;
alter table map_solar_systems drop column signatures_pasted_at;

-- The same scan on several tabs becomes one row: the one linked to an edge, else the one
-- edited last. The holes of the others are folded into its hole, worst value per field,
-- and their edges and far-side scans come along where there is room.
do $$
declare
    dup record;
    lose record;
    keep_id bigint;
    keep_hole bigint;
begin
    for dup in
        select map_root(map_id) as root, solar_system_id, signature_id
        from signatures group by 1, 2, 3 having count(*) > 1
    loop
        select s.id, s.wormhole_id into keep_id, keep_hole
        from signatures s
        where map_root(s.map_id) = dup.root
          and s.solar_system_id = dup.solar_system_id
          and s.signature_id = dup.signature_id
        order by (s.connection_id is not null) desc, (s."group" = 'wormhole') desc,
                 s.updated_at desc, s.id desc
        limit 1;
        for lose in
            select s.id, s.wormhole_id from signatures s
            where map_root(s.map_id) = dup.root
              and s.solar_system_id = dup.solar_system_id
              and s.signature_id = dup.signature_id
              and s.id <> keep_id
        loop
            if lose.wormhole_id is not null and keep_hole is not null
               and lose.wormhole_id <> keep_hole then
                update wormholes k
                   set mass_status = greatest(k.mass_status, l.mass_status),
                       time_status = greatest(k.time_status, l.time_status),
                       size = greatest(k.size, l.size),
                       preserve_mass = k.preserve_mass or l.preserve_mass
                  from wormholes l
                 where k.id = keep_hole and l.id = lose.wormhole_id;
                update map_connections c set wormhole_id = keep_hole
                 where c.wormhole_id = lose.wormhole_id
                   and not exists (select 1 from map_connections o
                                   where o.wormhole_id = keep_hole and o.map_id = c.map_id);
                update signatures s set wormhole_id = keep_hole
                 where s.wormhole_id = lose.wormhole_id and s.id <> lose.id
                   and not exists (select 1 from signatures o
                                   where o.wormhole_id = keep_hole
                                     and o.solar_system_id = s.solar_system_id);
            end if;
            update map_solar_systems set raised_by_signature_id = keep_id
             where raised_by_signature_id = lose.id;
            delete from signatures where id = lose.id;
        end loop;
    end loop;
end $$;

-- Onto the map, and off the placement: a scan no longer needs a node.
insert into map_systems (map_id, solar_system_id)
select distinct map_root(map_id), solar_system_id from signatures
on conflict do nothing;
alter table signatures drop constraint signatures_map_id_solar_system_id_fkey;
update signatures set map_id = map_root(map_id) where map_id <> map_root(map_id);
alter table signatures
    add foreign key (map_id, solar_system_id)
        references map_systems (map_id, solar_system_id) on delete cascade;

alter table signatures
    drop column connection_id, drop column size, drop column mass_status,
    drop column time_status, drop column time_status_updated_at;
alter table map_connections
    drop column mass_status, drop column time_status, drop column size,
    drop column time_status_updated_at, drop column preserve_mass;

delete from wormholes w
where not exists (select 1 from signatures s where s.wormhole_id = w.id)
  and not exists (select 1 from map_connections c where c.wormhole_id = w.id);

-- A hole has two ends, so at most one scan in a system, and is drawn once per tab.
create unique index signatures_one_per_hole_end
    on signatures (wormhole_id, solar_system_id) where wormhole_id is not null;
create unique index map_connections_one_per_hole_and_tab
    on map_connections (wormhole_id, map_id) where wormhole_id is not null;

-- ---------------------------------------------------------------------------------------
-- The rules. Each is held here, so no write path has to remember it.
-- ---------------------------------------------------------------------------------------

create function wormhole_new(root bigint) returns bigint language sql as $$
    insert into wormholes (map_id) values (root) returning id
$$;

-- A second hole that knows what the first one does: what a scan or an edge takes with it
-- when it leaves a hole it shared.
create function wormhole_copy(hole bigint) returns bigint language sql as $$
    insert into wormholes
        (map_id, mass_status, time_status, size, time_status_updated_at, preserve_mass)
    select map_id, mass_status, time_status, size, time_status_updated_at, preserve_mass
    from wormholes where id = hole
    returning id
$$;

-- A hole nothing points at is gone. Replaced in 0052, which adds what a removal set aside.
create function wormhole_release(hole bigint) returns void language sql as $$
    delete from wormholes w
    where w.id = hole
      and not exists (select 1 from signatures s where s.wormhole_id = w.id)
      and not exists (select 1 from map_connections c where c.wormhole_id = w.id)
$$;

-- The size a mapped hole has to be: a signature whose type identifies it (a maximum jump
-- mass; K162 carries none) says so, and the pilot's pick does not get a say. Only once
-- the hole is drawn: a lone scan keeps what was entered.
create function wormhole_locked_size(hole bigint) returns wormhole_size language sql stable as $$
    select map_size_for_jump_mass(t.max_mass_per_jump) as size
    from signatures s
    join signature_types st on st.id = s.signature_type_id
    join wormhole_types t on t.code = st.signature
    where s.wormhole_id = hole
      and t.max_mass_per_jump is not null
      and exists (select 1 from map_connections c where c.wormhole_id = hole)
    order by size desc
    limit 1
$$;

create function wormhole_settle(hole bigint) returns void language plpgsql as $$
declare
    locked wormhole_size := wormhole_locked_size(hole);
begin
    update wormholes set size = locked
    where id = hole and locked is not null and size is distinct from locked;
end $$;

-- What a deleted row pointed at, let go of. For every table that points at a hole.
create function wormhole_release_old() returns trigger language plpgsql as $$
begin
    perform wormhole_release(old.wormhole_id);
    return null;
end $$;

create function wormholes_before_update() returns trigger language plpgsql as $$
begin
    new.size := coalesce(wormhole_locked_size(new.id), new.size);
    -- A write that names the stamp itself (an undo, an import) keeps it.
    if new.time_status is distinct from old.time_status
       and new.time_status_updated_at is not distinct from old.time_status_updated_at then
        new.time_status_updated_at := now();
    end if;
    new.updated_at := now();
    return new;
end $$;

create trigger wormholes_before_update before update on wormholes
    for each row execute function wormholes_before_update();

-- A wormhole signature has a hole and nothing else does. The hole of a new row is made
-- after the insert, so an upsert that lands on an existing row makes none.
create function signatures_before_write() returns trigger language plpgsql as $$
begin
    if tg_op = 'INSERT' then
        new.map_id := map_root(new.map_id);
        insert into map_systems (map_id, solar_system_id)
        values (new.map_id, new.solar_system_id)
        on conflict do nothing;
    end if;
    if new."group" <> 'wormhole' then
        new.wormhole_id := null;
    elsif tg_op = 'UPDATE' and new.wormhole_id is null then
        new.wormhole_id := wormhole_new(new.map_id);
    end if;
    return new;
end $$;

create trigger signatures_before_insert before insert on signatures
    for each row execute function signatures_before_write();
create trigger signatures_before_update before update of "group", wormhole_id on signatures
    for each row execute function signatures_before_write();

create function signatures_after_write() returns trigger language plpgsql as $$
begin
    if tg_op = 'INSERT' then
        if new."group" = 'wormhole' and new.wormhole_id is null then
            update signatures set wormhole_id = wormhole_new(new.map_id) where id = new.id;
        else
            perform wormhole_settle(new.wormhole_id);
        end if;
    else
        if old.wormhole_id is distinct from new.wormhole_id then
            perform wormhole_release(old.wormhole_id);
        end if;
        perform wormhole_settle(new.wormhole_id);
    end if;
    return null;
end $$;

create trigger signatures_after_insert after insert on signatures
    for each row execute function signatures_after_write();
-- By what changed, not by what the statement named: the hole is cleared and made by the
-- trigger before this one, which a column list would not see.
create trigger signatures_after_update after update on signatures
    for each row
    when (old.wormhole_id is distinct from new.wormhole_id
          or old.signature_type_id is distinct from new.signature_type_id)
    execute function signatures_after_write();
create trigger signatures_after_delete after delete on signatures
    for each row when (old.wormhole_id is not null)
    execute function wormhole_release_old();

-- The same for an edge: a wormhole edge has a hole, a stargate has none.
-- As for a signature, the hole of a new edge is made after the insert.
create function map_connections_before_write() returns trigger language plpgsql as $$
begin
    if new.type <> 'wormhole' then
        new.wormhole_id := null;
    elsif tg_op = 'UPDATE' and new.wormhole_id is null then
        new.wormhole_id := wormhole_new(map_root(new.map_id));
    end if;
    return new;
end $$;

create trigger map_connections_before_insert before insert on map_connections
    for each row execute function map_connections_before_write();
create trigger map_connections_before_update
    before update of type, wormhole_id on map_connections
    for each row execute function map_connections_before_write();

create function map_connections_after_write() returns trigger language plpgsql as $$
begin
    if tg_op = 'INSERT' then
        if new.type = 'wormhole' and new.wormhole_id is null then
            update map_connections set wormhole_id = wormhole_new(map_root(new.map_id))
            where id = new.id;
        else
            perform wormhole_settle(new.wormhole_id);
        end if;
    else
        if old.wormhole_id is distinct from new.wormhole_id then
            perform wormhole_release(old.wormhole_id);
        end if;
        perform wormhole_settle(new.wormhole_id);
    end if;
    return null;
end $$;

create trigger map_connections_after_insert after insert on map_connections
    for each row execute function map_connections_after_write();
create trigger map_connections_after_update after update on map_connections
    for each row when (old.wormhole_id is distinct from new.wormhole_id)
    execute function map_connections_after_write();
create trigger map_connections_after_delete after delete on map_connections
    for each row when (old.wormhole_id is not null)
    execute function wormhole_release_old();

-- Saying a scan is this edge's hole makes the two holes one: the worst value per field,
-- as two reports of the same hole would. The scan that held this side before goes loose
-- with a copy of what it knew. A scan that was another edge's on the same tab leaves that
-- hole alone and only changes sides; otherwise whatever shared its hole comes with it,
-- but for what has no room, which keeps a copy.
create function wormhole_link(sig bigint, conn bigint) returns void language plpgsql as $$
declare
    scan_hole bigint;
    scan_system bigint;
    edge_hole bigint;
    edge_tab bigint;
begin
    select wormhole_id, solar_system_id into strict scan_hole, scan_system
    from signatures where id = sig;
    select wormhole_id, map_id into strict edge_hole, edge_tab
    from map_connections where id = conn;
    if scan_hole is null or edge_hole is null then
        raise exception 'only a wormhole signature links to a wormhole connection';
    end if;
    if scan_hole = edge_hole then
        return;
    end if;

    update signatures o set wormhole_id = wormhole_copy(edge_hole), updated_at = now()
    where o.wormhole_id = edge_hole and o.solar_system_id = scan_system;

    update wormholes k
       set mass_status = greatest(k.mass_status, l.mass_status),
           time_status = greatest(k.time_status, l.time_status),
           size = greatest(k.size, l.size),
           preserve_mass = k.preserve_mass or l.preserve_mass
      from wormholes l
     where k.id = edge_hole and l.id = scan_hole;

    if exists (select 1 from map_connections x
               where x.wormhole_id = scan_hole and x.map_id = edge_tab) then
        update signatures set wormhole_id = edge_hole where id = sig;
        return;
    end if;

    update map_connections x set wormhole_id = wormhole_copy(scan_hole)
    where x.wormhole_id = scan_hole
      and exists (select 1 from map_connections o
                  where o.wormhole_id = edge_hole and o.map_id = x.map_id);
    update signatures x set wormhole_id = wormhole_copy(scan_hole)
    where x.wormhole_id = scan_hole and x.id <> sig
      and exists (select 1 from signatures o
                  where o.wormhole_id = edge_hole and o.solar_system_id = x.solar_system_id);
    update map_connections set wormhole_id = edge_hole where wormhole_id = scan_hole;
    update signatures set wormhole_id = edge_hole where wormhole_id = scan_hole;
end $$;

-- Letting a scan go from the edge a tab draws for it: it keeps what it last knew, in a
-- hole of its own.
create function wormhole_unlink(sig bigint, tab bigint) returns void language sql as $$
    update signatures s set wormhole_id = wormhole_copy(s.wormhole_id)
    where s.id = sig
      and exists (select 1 from map_connections c
                  where c.wormhole_id = s.wormhole_id and c.map_id = tab)
$$;

-- ---------------------------------------------------------------------------------------
-- What a tab sees. The API still speaks of a signature's connection and of a connection's
-- mass: these put the hole's state back beside the row, and name the edge the given tab
-- draws for a scan.
-- ---------------------------------------------------------------------------------------

create view tab_signatures as
    select s.id, t.id as map_id, s.solar_system_id, s.signature_id, s."group",
           s.signature_type_id, s.name, w.size, w.mass_status, w.time_status,
           w.time_status_updated_at, c.id as connection_id, s.wormhole_id, s.created_at,
           greatest(s.updated_at, w.updated_at) as updated_at
    from signatures s
    join maps t on coalesce(t.parent_id, t.id) = s.map_id
    left join wormholes w on w.id = s.wormhole_id
    left join map_connections c on c.wormhole_id = s.wormhole_id and c.map_id = t.id;

create view tab_connections as
    select c.id, c.map_id, c.from_system, c.to_system, c.type, w.mass_status,
           w.time_status, w.size, w.time_status_updated_at,
           coalesce(w.preserve_mass, false) as preserve_mass, c.wormhole_id, c.created_at,
           greatest(c.updated_at, w.updated_at) as updated_at
    from map_connections c
    left join wormholes w on w.id = c.wormhole_id;
