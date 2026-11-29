-- (29/11) Fleet reports: what each pilot's SimFleet sends (a summary, the
-- finished flights and the installed add-ons) and the private admin website
-- that reads it.
--
-- · The tables live in the `fleet` schema, which the API does not expose.
-- · SimFleet writes through `public.fleet_report(payload)`: only a signed-in
--   user with an active licence, and only their own rows.
-- · Everything is read through `public.admin_*`, which answer only an e-mail
--   listed in `fleet.admins`. That list is filled by hand in the SQL editor
--   (never in this repository):
--     insert into fleet.admins (email) values ('<owner e-mail>');

create schema if not exists fleet;
revoke all on schema fleet from public, anon, authenticated;

create table if not exists fleet.admins (
  email text primary key
);

create table if not exists fleet.pilot_stats (
  user_id          uuid primary key references auth.users (id) on delete cascade,
  app_version      text,
  sim              text,
  device_name      text,
  flights          int     not null default 0,
  flight_hours     numeric not null default 0,
  distance_nm      numeric not null default 0,
  avg_landing_fpm  int,
  best_landing_fpm int,
  addons           int     not null default 0,
  last_flight_at   timestamptz,
  reported_at      timestamptz not null default now()
);

create table if not exists fleet.flights (
  user_id          uuid not null references auth.users (id) on delete cascade,
  local_id         bigint not null,          -- the flight's id in the pilot's SimFleet
  started_at       timestamptz,
  ended_at         timestamptz,
  origin_icao      text,
  destination_icao text,
  aircraft         text,
  registration     text,
  airline          text,
  flight_number    text,
  flight_time_s    int,
  distance_nm      numeric,
  max_altitude_ft  int,
  landing_fpm      int,
  score_grade      text,
  score_total      int,
  score_max        int,
  passengers       int,
  fuel_used_kg     numeric,
  primary key (user_id, local_id)
);
create index if not exists flights_recent_idx on fleet.flights (user_id, started_at desc);

create table if not exists fleet.addons (
  user_id    uuid not null references auth.users (id) on delete cascade,
  sim        text not null,                  -- 2020 / 2024
  package    text not null,                  -- folder name in Community
  title      text,
  creator    text,
  version    text,
  kind       text,                           -- aircraft, airport, scenery, livery, …
  enabled    boolean not null default true,
  primary key (user_id, sim, package)
);

alter table fleet.admins      enable row level security;
alter table fleet.pilot_stats enable row level security;
alter table fleet.flights     enable row level security;
alter table fleet.addons      enable row level security;
-- No policies: nobody reads or writes the tables directly, only the
-- functions below (security definer).

-- ------------------------------------------------------------------ helpers
create or replace function licensing.has_active_license() returns boolean
language sql stable security definer set search_path = '' as $$
  select exists (
    select 1 from licensing.licenses l
    where l.user_id = auth.uid()
      and l.status = 'active'
      and (l.expires_at is null or l.expires_at > now())
  );
$$;
revoke all on function licensing.has_active_license() from public, anon;
grant execute on function licensing.has_active_license() to authenticated;

create or replace function fleet.is_admin() returns boolean
language sql stable security definer set search_path = '' as $$
  select coalesce((auth.jwt() ->> 'email'), '') <> ''
     and exists (select 1 from fleet.admins a where lower(a.email) = lower(auth.jwt() ->> 'email'));
$$;
revoke all on function fleet.is_admin() from public, anon, authenticated;

-- ------------------------------------------------------------------ SimFleet → server
-- payload: {
--   "appVersion": "10.2.0", "sim": "2024", "deviceName": "PC",
--   "stats": { "flights": 12, "flightHours": 30.5, "distanceNm": 8000,
--              "avgLandingFpm": -180, "bestLandingFpm": -60, "lastFlightAt": "…" },
--   "flights": [ { "localId": 1, "startedAt": "…", … } ],   -- every finished flight
--   "addons":  [ { "sim": "2024", "package": "…", … } ]     -- every installed add-on
-- }
-- Flights and add-ons are the full current lists: what is not sent is removed.
create or replace function public.fleet_report(payload jsonb) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare
  uid uuid := auth.uid();
  n_flights int;
  n_addons int;
begin
  if uid is null or not licensing.has_active_license() then
    raise exception 'license_required' using errcode = '42501';
  end if;
  if jsonb_typeof(payload -> 'flights') is distinct from 'array'
     or jsonb_typeof(payload -> 'addons') is distinct from 'array' then
    raise exception 'bad_payload' using errcode = '22023';
  end if;
  if jsonb_array_length(payload -> 'flights') > 20000 or jsonb_array_length(payload -> 'addons') > 5000 then
    raise exception 'too_large' using errcode = '54000';
  end if;

  insert into fleet.pilot_stats as s (user_id, app_version, sim, device_name, flights, flight_hours,
      distance_nm, avg_landing_fpm, best_landing_fpm, addons, last_flight_at, reported_at)
  values (uid,
      left(payload ->> 'appVersion', 32),
      left(payload ->> 'sim', 16),
      left(payload ->> 'deviceName', 64),
      coalesce((payload -> 'stats' ->> 'flights')::int, 0),
      coalesce((payload -> 'stats' ->> 'flightHours')::numeric, 0),
      coalesce((payload -> 'stats' ->> 'distanceNm')::numeric, 0),
      (payload -> 'stats' ->> 'avgLandingFpm')::int,
      (payload -> 'stats' ->> 'bestLandingFpm')::int,
      jsonb_array_length(payload -> 'addons'),
      (payload -> 'stats' ->> 'lastFlightAt')::timestamptz,
      now())
  on conflict (user_id) do update set
      app_version = excluded.app_version, sim = excluded.sim, device_name = excluded.device_name,
      flights = excluded.flights, flight_hours = excluded.flight_hours, distance_nm = excluded.distance_nm,
      avg_landing_fpm = excluded.avg_landing_fpm, best_landing_fpm = excluded.best_landing_fpm,
      addons = excluded.addons, last_flight_at = excluded.last_flight_at, reported_at = now();

  delete from fleet.flights where user_id = uid;
  insert into fleet.flights (user_id, local_id, started_at, ended_at, origin_icao, destination_icao,
      aircraft, registration, airline, flight_number, flight_time_s, distance_nm, max_altitude_ft,
      landing_fpm, score_grade, score_total, score_max, passengers, fuel_used_kg)
  select uid, (f ->> 'localId')::bigint, (f ->> 'startedAt')::timestamptz, (f ->> 'endedAt')::timestamptz,
      left(f ->> 'originIcao', 8), left(f ->> 'destinationIcao', 8), left(f ->> 'aircraft', 160),
      left(f ->> 'registration', 16), left(f ->> 'airline', 64), left(f ->> 'flightNumber', 16),
      (f ->> 'flightTimeS')::int, (f ->> 'distanceNm')::numeric, (f ->> 'maxAltitudeFt')::int,
      (f ->> 'landingFpm')::int, left(f ->> 'scoreGrade', 4), (f ->> 'scoreTotal')::int,
      (f ->> 'scoreMax')::int, (f ->> 'passengers')::int, (f ->> 'fuelUsedKg')::numeric
  from jsonb_array_elements(payload -> 'flights') f
  where f ->> 'localId' is not null
  on conflict (user_id, local_id) do nothing;
  get diagnostics n_flights = row_count;

  delete from fleet.addons where user_id = uid;
  insert into fleet.addons (user_id, sim, package, title, creator, version, kind, enabled)
  select uid, left(coalesce(a ->> 'sim', ''), 16), left(a ->> 'package', 200), left(a ->> 'title', 200),
      left(a ->> 'creator', 120), left(a ->> 'version', 40), left(a ->> 'kind', 40),
      coalesce((a ->> 'enabled')::boolean, true)
  from jsonb_array_elements(payload -> 'addons') a
  where coalesce(a ->> 'package', '') <> ''
  on conflict (user_id, sim, package) do nothing;
  get diagnostics n_addons = row_count;

  return jsonb_build_object('flights', n_flights, 'addons', n_addons);
end;
$$;
revoke all on function public.fleet_report(jsonb) from public, anon;
grant execute on function public.fleet_report(jsonb) to authenticated;

-- ------------------------------------------------------------------ admin website
create or replace function public.admin_is_admin() returns boolean
language sql stable security definer set search_path = '' as $$
  select fleet.is_admin();
$$;
revoke all on function public.admin_is_admin() from public, anon;
grant execute on function public.admin_is_admin() to authenticated;

-- Everything the dashboard shows, in one call.
create or replace function public.admin_dashboard() returns jsonb
language plpgsql stable security definer set search_path = '' as $$
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  return jsonb_build_object(
    'generatedAt', now(),
    'pilots', coalesce((
      select jsonb_agg(row order by row ->> 'lastSeenAt' desc nulls last)
      from (
        select jsonb_build_object(
          'userId', p.user_id,
          'email', p.email,
          'name', p.display_name,
          'status', l.status,
          'signedUpAt', p.created_at,
          'lastSeenAt', greatest(p.last_seen_at, (select max(d.last_validated_at) from licensing.devices d where d.license_id = l.id)),
          'devices', coalesce((select jsonb_agg(jsonb_build_object(
                'name', d.device_name, 'version', d.app_version, 'status', d.status,
                'firstActivatedAt', d.first_activated_at, 'lastValidatedAt', d.last_validated_at)
              order by d.last_validated_at desc nulls last)
            from licensing.devices d where d.license_id = l.id), '[]'::jsonb),
          'stats', (select to_jsonb(s) - 'user_id' from fleet.pilot_stats s where s.user_id = p.user_id),
          'lastFlight', (select to_jsonb(f) - 'user_id' from fleet.flights f
                         where f.user_id = p.user_id order by f.started_at desc nulls last limit 1)
        ) as row
        from licensing.profiles p
        left join licensing.licenses l on l.user_id = p.user_id
      ) t), '[]'::jsonb),
    'recentFlights', coalesce((
      select jsonb_agg(to_jsonb(x)) from (
        select f.*, p.email, p.display_name as name
        from fleet.flights f join licensing.profiles p on p.user_id = f.user_id
        order by f.started_at desc nulls last limit 10) x), '[]'::jsonb),
    'recentEvents', coalesce((
      select jsonb_agg(to_jsonb(x)) from (
        select e.created_at, p.email, e.kind, e.detail, e.app_version, d.device_name
        from licensing.events e
        left join licensing.profiles p on p.user_id = e.user_id
        left join licensing.devices d on d.id = e.device_id
        where e.kind <> 'validate'
        order by e.created_at desc limit 25) x), '[]'::jsonb)
  );
end;
$$;
revoke all on function public.admin_dashboard() from public, anon;
grant execute on function public.admin_dashboard() to authenticated;

-- One pilot: every flight, the add-ons and the activity.
create or replace function public.admin_pilot(p_user uuid) returns jsonb
language plpgsql stable security definer set search_path = '' as $$
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  return jsonb_build_object(
    'profile', (select to_jsonb(p) from licensing.profiles p where p.user_id = p_user),
    'license', (select to_jsonb(l) - 'notes' from licensing.licenses l where l.user_id = p_user),
    'devices', coalesce((select jsonb_agg(to_jsonb(d) - 'device_hash' order by d.last_validated_at desc nulls last)
                         from licensing.devices d join licensing.licenses l on l.id = d.license_id
                         where l.user_id = p_user), '[]'::jsonb),
    'stats', (select to_jsonb(s) - 'user_id' from fleet.pilot_stats s where s.user_id = p_user),
    'flights', coalesce((select jsonb_agg(to_jsonb(f) - 'user_id' order by f.started_at desc nulls last)
                         from fleet.flights f where f.user_id = p_user), '[]'::jsonb),
    'addons', coalesce((select jsonb_agg(to_jsonb(a) - 'user_id' order by a.sim, a.kind, a.title)
                        from fleet.addons a where a.user_id = p_user), '[]'::jsonb),
    'events', coalesce((select jsonb_agg(to_jsonb(x)) from (
                         select e.created_at, e.kind, e.detail, e.app_version, e.ip, d.device_name
                         from licensing.events e left join licensing.devices d on d.id = e.device_id
                         where e.user_id = p_user order by e.created_at desc limit 100) x), '[]'::jsonb)
  );
end;
$$;
revoke all on function public.admin_pilot(uuid) from public, anon;
grant execute on function public.admin_pilot(uuid) to authenticated;
