-- Who scanned a signature and who last changed it. The acting character is named once per
-- transaction (`ws.character_id`, set where a map command opens its transaction) and
-- stamped by trigger, so a paste, a jump, an undo and an import all say who without each
-- of their writes having to. Background work names nobody.

create function acting_character() returns bigint language sql stable as $$
    select nullif(current_setting('ws.character_id', true), '')::bigint
$$;

alter table signatures
    add column created_by bigint references characters (id) on delete set null,
    add column updated_by bigint references characters (id) on delete set null;
alter table removed_signatures
    add column created_by bigint references characters (id) on delete set null,
    add column updated_by bigint references characters (id) on delete set null;

-- A row put back as it was (an undo, a restore) carries the time it was first scanned, and
-- keeps whoever scanned it, nobody included: only a row made now is made by whoever acts.
-- A paste writes every row of the system again to keep it from expiring: only a row it
-- changed is one it edited.
create function signatures_stamp_author() returns trigger language plpgsql as $$
begin
    if tg_op = 'INSERT' then
        if new.created_at = now() then
            new.created_by := coalesce(new.created_by, acting_character());
        end if;
        new.updated_by := coalesce(new.updated_by, acting_character());
    elsif (new.signature_id, new."group", new.signature_type_id, new.name, new.wormhole_id)
          is distinct from
          (old.signature_id, old."group", old.signature_type_id, old.name, old.wormhole_id)
    then
        new.updated_by := acting_character();
    end if;
    return new;
end $$;

create trigger signatures_stamp_author_insert before insert on signatures
    for each row execute function signatures_stamp_author();
create trigger signatures_stamp_author_update before update on signatures
    for each row execute function signatures_stamp_author();

-- Mass, lifetime and size are the hole's, and show on the signature at either end of it:
-- whoever sets one has changed both. A hole that aged on its own was changed by nobody,
-- and whoever touched the signature last stays named.
create function wormholes_stamp_signatures() returns trigger language plpgsql as $$
begin
    update signatures set updated_by = acting_character()
    where wormhole_id = new.id and updated_by is distinct from acting_character();
    return null;
end $$;

create trigger wormholes_stamp_signatures after update on wormholes
    for each row
    when ((new.mass_status, new.time_status, new.size)
              is distinct from (old.mass_status, old.time_status, old.size)
          and acting_character() is not null)
    execute function wormholes_stamp_signatures();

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
         wormhole_id, created_at, updated_at, created_by, updated_by)
    select s.id, s.map_id, s.solar_system_id, s.signature_id, s."group",
           s.signature_type_id, s.name, s.wormhole_id, s.created_at, s.updated_at,
           s.created_by, s.updated_by
    from signatures s
    where s.id = any(ids);
    delete from signatures where id = any(ids);
end $$;

create or replace view tab_signatures as
    select s.id, t.id as map_id, s.solar_system_id, s.signature_id, s."group",
           s.signature_type_id, s.name, w.size, w.mass_status, w.time_status,
           w.time_status_updated_at, c.id as connection_id, s.wormhole_id, s.created_at,
           greatest(s.updated_at, w.updated_at) as updated_at, s.created_by, s.updated_by
    from signatures s
    join maps t on coalesce(t.parent_id, t.id) = s.map_id
    left join wormholes w on w.id = s.wormhole_id
    left join map_connections c on c.wormhole_id = s.wormhole_id and c.map_id = t.id;

-- What the history still knows, which is a week: a row and the step that made it were
-- written in one transaction, so they carry the same time.
alter table signatures disable trigger signatures_stamp_author_update;
update signatures s
set created_by = e.character_id, updated_by = e.character_id
from map_events e
where e.created_at = s.created_at
  and map_root(e.map_id) = s.map_id
  and e.character_id is not null
  and exists (select 1 from characters c where c.id = e.character_id);
alter table signatures enable trigger signatures_stamp_author_update;
