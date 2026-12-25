-- The size an identified hole locks its connection to, in the website's bands.
--
-- 0019 drew its own lines: Medium up to 300,000,000 kg and Large up to 1,000,000,000 kg,
-- inclusive. The website (`sizeForJumpMass`) and the desktop app (`size_for_jump_mass`)
-- draw them at 62,000,000 and 375,000,000. So a D792 (1,000,000,000 kg) showed Extra large
-- in its signature's details and L on its connection, and C729 (410,000,000 kg) the same.
--
-- The database now uses the same bands as the other two: Small up to 5,000,000 kg, Medium
-- up to 62,000,000, Large up to 375,000,000, Extra large above.

create or replace function map_size_for_jump_mass(kg bigint)
returns wormhole_size language sql immutable as $$
    select case
        when kg is null then null
        when kg <= 5000000 then 'small'::wormhole_size
        when kg <= 62000000 then 'medium'::wormhole_size
        when kg <= 375000000 then 'large'::wormhole_size
        else 'xl'::wormhole_size
    end;
$$;

-- Holes already identified take the size the new bands give them. The update trigger
-- applies the locked size itself; this only names the rows it has to touch.
update wormholes w
set size = locked.size
from (select id, wormhole_locked_size(id) as size from wormholes) locked
where locked.id = w.id
  and locked.size is not null
  and w.size is distinct from locked.size;
