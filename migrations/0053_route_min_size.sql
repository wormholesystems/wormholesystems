-- The smallest wormhole a user's routes still take, for the ship they fly: 'small' takes
-- every hole. A hole nobody has sized yet is taken whatever this says.
alter table map_user_settings
    add column route_min_size wormhole_size not null default 'small';
