-- Proximity with a starting point only: how the route from there to the target is chosen,
-- in the route planner's own terms (which holes it still takes by lifetime, mass and size,
-- what it prefers, whether EVE Scout's holes count). Empty is the defaults: every hole,
-- fewest gate jumps, which is what such an alert did before it could choose.
alter table map_alerts add column route jsonb not null default '{}'::jsonb;
