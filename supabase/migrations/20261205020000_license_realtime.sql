-- Licence changes reach the open app at once.
--
-- Before, the app found out at its next re-check (every 5 minutes). Now any
-- change to a licence (status, expiry) or to one of its devices (blocked,
-- released) broadcasts an empty "changed" event on the public Realtime topic
-- `license-<user id>`. The app listens there and re-checks with the licence
-- service right away. The event carries nothing: the decision still comes
-- from the signed answer of the licence service, so a forged event can at
-- most cause one extra re-check.

create or replace function licensing.broadcast_license_change() returns trigger
language plpgsql security definer set search_path = '' as $$
declare
  uid uuid;
begin
  if tg_table_name = 'licenses' then
    uid := coalesce(new.user_id, old.user_id);
  else
    select l.user_id into uid from licensing.licenses l
    where l.id = coalesce(new.license_id, old.license_id);
  end if;
  if uid is not null then
    begin
      perform realtime.send('{}'::jsonb, 'changed', 'license-' || uid::text, false);
    exception when others then
      -- Never block the licence change itself: the 5-minute re-check remains.
      null;
    end;
  end if;
  return null;
end;
$$;
revoke all on function licensing.broadcast_license_change() from public, anon, authenticated;

drop trigger if exists licenses_broadcast on licensing.licenses;
create trigger licenses_broadcast
  after update of status, expires_at or delete on licensing.licenses
  for each row execute function licensing.broadcast_license_change();

drop trigger if exists devices_broadcast on licensing.devices;
create trigger devices_broadcast
  after update of status or delete on licensing.devices
  for each row execute function licensing.broadcast_license_change();
