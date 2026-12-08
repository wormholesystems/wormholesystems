-- Whether a user's jumps are mapped while they fly a capsule. Off unless asked for: a pod
-- that changes system has as likely woken up in a clone as taken a hole.
alter table map_user_settings add column track_capsules boolean not null default false;
