-- SimFleet licensing: users, licences, devices and an activation history.
--
-- The desktop app never writes these tables. It signs in with Google
-- (Supabase Auth) and calls the `license` Edge Function, which runs with the
-- service role, applies the rules and returns a lease signed with a key that
-- only the function knows. Signed-in users may only READ their own rows.
--
-- Admin: licences are created `pending` when a user first signs in; the
-- owner turns them `active` from the dashboard (or with the SQL helpers at
-- the end of this file).

create schema if not exists licensing;

-- ------------------------------------------------------------------ profiles
create table if not exists licensing.profiles (
  user_id      uuid primary key references auth.users (id) on delete cascade,
  email        text not null,
  display_name text,
  created_at   timestamptz not null default now(),
  last_seen_at timestamptz
);

-- ------------------------------------------------------------------ licences
create table if not exists licensing.licenses (
  id          uuid primary key default gen_random_uuid(),
  user_id     uuid not null unique references auth.users (id) on delete cascade,
  status      text not null default 'pending'
              check (status in ('pending', 'active', 'suspended', 'revoked')),
  max_devices int  not null default 1 check (max_devices between 1 and 10),
  expires_at  timestamptz,               -- null = no end date
  notes       text,
  created_at  timestamptz not null default now(),
  updated_at  timestamptz not null default now()
);

-- ------------------------------------------------------------------ devices
create table if not exists licensing.devices (
  id                 uuid primary key default gen_random_uuid(),
  license_id         uuid not null references licensing.licenses (id) on delete cascade,
  device_hash        text not null,      -- salted hash computed by the app, never the raw id
  device_name        text,
  app_version        text,
  status             text not null default 'active'
                     check (status in ('active', 'released', 'blocked')),
  first_activated_at timestamptz not null default now(),
  last_validated_at  timestamptz,
  released_at        timestamptz,
  unique (license_id, device_hash)
);

-- ------------------------------------------------------------------ history
create table if not exists licensing.events (
  id          bigint generated always as identity primary key,
  user_id     uuid references auth.users (id) on delete set null,
  license_id  uuid references licensing.licenses (id) on delete set null,
  device_id   uuid references licensing.devices (id) on delete set null,
  kind        text not null,             -- signup, activate, validate, deactivate, deny, status
  detail      text,
  app_version text,
  ip          text,
  created_at  timestamptz not null default now()
);
create index if not exists events_user_idx on licensing.events (user_id, created_at desc);

-- Lease numbers already issued (a lease is single-use proof of a check).
create table if not exists licensing.lease_nonces (
  nonce      text primary key,
  device_id  uuid references licensing.devices (id) on delete cascade,
  issued_at  timestamptz not null default now(),
  expires_at timestamptz not null
);

-- ------------------------------------------------------------------ triggers
create or replace function licensing.touch_updated_at() returns trigger
language plpgsql as $$
begin
  new.updated_at := now();
  return new;
end $$;

drop trigger if exists licenses_touch on licensing.licenses;
create trigger licenses_touch before update on licensing.licenses
  for each row execute function licensing.touch_updated_at();

-- Status changes are recorded in the history.
create or replace function licensing.log_status() returns trigger
language plpgsql security definer set search_path = '' as $$
begin
  if new.status is distinct from old.status then
    insert into licensing.events (user_id, license_id, kind, detail)
    values (new.user_id, new.id, 'status', old.status || ' -> ' || new.status);
  end if;
  return new;
end $$;

drop trigger if exists licenses_status_log on licensing.licenses;
create trigger licenses_status_log after update on licensing.licenses
  for each row execute function licensing.log_status();

-- Every new account gets a profile and a pending licence.
create or replace function licensing.on_new_user() returns trigger
language plpgsql security definer set search_path = '' as $$
begin
  insert into licensing.profiles (user_id, email, display_name)
  values (new.id, coalesce(new.email, ''),
          coalesce(new.raw_user_meta_data ->> 'full_name', new.raw_user_meta_data ->> 'name'))
  on conflict (user_id) do nothing;
  insert into licensing.licenses (user_id) values (new.id)
  on conflict (user_id) do nothing;
  insert into licensing.events (user_id, kind) values (new.id, 'signup');
  return new;
end $$;

drop trigger if exists on_auth_user_created_licensing on auth.users;
create trigger on_auth_user_created_licensing after insert on auth.users
  for each row execute function licensing.on_new_user();

-- ------------------------------------------------------------------ access
-- Row level security everywhere; no INSERT/UPDATE/DELETE policy for app
-- users, so only the service role (the Edge Function, the dashboard) writes.
alter table licensing.profiles     enable row level security;
alter table licensing.licenses     enable row level security;
alter table licensing.devices      enable row level security;
alter table licensing.events       enable row level security;
alter table licensing.lease_nonces enable row level security;

drop policy if exists "own profile" on licensing.profiles;
create policy "own profile" on licensing.profiles
  for select to authenticated using (user_id = auth.uid());

drop policy if exists "own licence" on licensing.licenses;
create policy "own licence" on licensing.licenses
  for select to authenticated using (user_id = auth.uid());

drop policy if exists "own devices" on licensing.devices;
create policy "own devices" on licensing.devices
  for select to authenticated using (
    license_id in (select id from licensing.licenses where user_id = auth.uid()));

revoke all on all tables in schema licensing from anon, authenticated;
grant usage on schema licensing to authenticated, service_role;
grant select on licensing.profiles, licensing.licenses, licensing.devices to authenticated;
grant all on all tables in schema licensing to service_role;
grant all on all sequences in schema licensing to service_role;

-- ------------------------------------------------------------------ admin views
-- Read them in the SQL editor or the Table editor (schema "licensing").
create or replace view licensing.overview as
select p.email,
       p.display_name,
       l.status,
       l.max_devices,
       l.expires_at,
       (select count(*) from licensing.devices d where d.license_id = l.id and d.status = 'active') as active_devices,
       (select min(d.first_activated_at) from licensing.devices d where d.license_id = l.id) as first_activation,
       (select max(d.last_validated_at) from licensing.devices d where d.license_id = l.id) as last_validation,
       p.last_seen_at,
       p.created_at as signed_up_at,
       l.id as license_id,
       p.user_id
from licensing.profiles p
join licensing.licenses l on l.user_id = p.user_id;

create or replace view licensing.device_list as
select p.email, d.device_name, d.app_version, d.status, d.first_activated_at,
       d.last_validated_at, d.released_at, d.id as device_id, l.id as license_id
from licensing.devices d
join licensing.licenses l on l.id = d.license_id
join licensing.profiles p on p.user_id = l.user_id;

create or replace view licensing.history as
select e.created_at, p.email, e.kind, e.detail, e.app_version, e.ip, d.device_name
from licensing.events e
left join licensing.profiles p on p.user_id = e.user_id
left join licensing.devices d on d.id = e.device_id;

revoke all on licensing.overview, licensing.device_list, licensing.history from anon, authenticated;

-- ------------------------------------------------------------------ admin helpers
-- select licensing.set_status('someone@gmail.com', 'active');
create or replace function licensing.set_status(p_email text, p_status text)
returns text language plpgsql security definer set search_path = '' as $$
declare n int;
begin
  update licensing.licenses l set status = p_status
  from licensing.profiles p
  where p.user_id = l.user_id and lower(p.email) = lower(p_email);
  get diagnostics n = row_count;
  return case when n = 0 then 'no user with that email' else 'ok' end;
end $$;

-- select licensing.release_devices('someone@gmail.com');   -- frees their PC slot
create or replace function licensing.release_devices(p_email text)
returns int language plpgsql security definer set search_path = '' as $$
declare n int;
begin
  update licensing.devices d set status = 'released', released_at = now()
  from licensing.licenses l, licensing.profiles p
  where d.license_id = l.id and p.user_id = l.user_id
    and lower(p.email) = lower(p_email) and d.status = 'active';
  get diagnostics n = row_count;
  insert into licensing.events (user_id, license_id, kind, detail)
  select l.user_id, l.id, 'deactivate', 'released by admin (' || n || ')'
  from licensing.licenses l join licensing.profiles p on p.user_id = l.user_id
  where lower(p.email) = lower(p_email);
  return n;
end $$;

revoke all on function licensing.set_status(text, text), licensing.release_devices(text)
  from public, anon, authenticated;
