-- (29/11) Admin website, second part:
--  · the errors each pilot's SimFleet logs, sent with the fleet report;
--  · licence management from the website: status, forever or until a date,
--    how many PCs, notes, and freeing a pilot's PC.
-- Everything answers only `fleet.admins` (see 20261129000000_fleet_reports.sql).

create table if not exists fleet.errors (
  id          bigint generated always as identity primary key,
  user_id     uuid not null references auth.users (id) on delete cascade,
  occurred_at timestamptz not null,
  target      text,
  message     text not null,
  count       int not null default 1,
  app_version text,
  received_at timestamptz not null default now(),
  unique (user_id, occurred_at, message)
);
create index if not exists errors_recent_idx on fleet.errors (occurred_at desc);
alter table fleet.errors enable row level security;

-- ------------------------------------------------------------------ SimFleet → server
-- Same as before, plus "errors": [ { "at", "target", "message", "count" } ]
-- (appended, the newest 1000 per pilot are kept).
create or replace function public.fleet_report(payload jsonb) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare
  uid uuid := auth.uid();
  n_flights int;
  n_addons int;
  n_errors int := 0;
begin
  if uid is null or not licensing.has_active_license() then
    raise exception 'license_required' using errcode = '42501';
  end if;
  if jsonb_typeof(payload -> 'flights') is distinct from 'array'
     or jsonb_typeof(payload -> 'addons') is distinct from 'array' then
    raise exception 'bad_payload' using errcode = '22023';
  end if;
  if jsonb_array_length(payload -> 'flights') > 20000 or jsonb_array_length(payload -> 'addons') > 5000
     or jsonb_array_length(coalesce(payload -> 'errors', '[]'::jsonb)) > 500 then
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

  if jsonb_typeof(payload -> 'errors') = 'array' then
    insert into fleet.errors (user_id, occurred_at, target, message, count, app_version)
    select uid, coalesce((e ->> 'at')::timestamptz, now()), left(e ->> 'target', 64),
        left(e ->> 'message', 1000), greatest(coalesce((e ->> 'count')::int, 1), 1),
        left(payload ->> 'appVersion', 32)
    from jsonb_array_elements(payload -> 'errors') e
    where coalesce(e ->> 'message', '') <> ''
    on conflict (user_id, occurred_at, message) do update set count = excluded.count;
    get diagnostics n_errors = row_count;
    delete from fleet.errors where user_id = uid and id not in (
      select id from fleet.errors where user_id = uid order by occurred_at desc limit 1000);
  end if;

  return jsonb_build_object('flights', n_flights, 'addons', n_addons, 'errors', n_errors);
end;
$$;
revoke all on function public.fleet_report(jsonb) from public, anon;
grant execute on function public.fleet_report(jsonb) to authenticated;

-- ------------------------------------------------------------------ licence management
-- p_expires_at null = forever. Every change goes to the history.
create or replace function public.admin_set_license(
  p_user uuid, p_status text, p_expires_at timestamptz, p_max_devices int, p_notes text
) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare l licensing.licenses;
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  if p_status not in ('pending', 'active', 'suspended', 'revoked') then
    raise exception 'bad_status' using errcode = '22023';
  end if;
  if p_max_devices is null or p_max_devices not between 1 and 10 then
    raise exception 'bad_max_devices' using errcode = '22023';
  end if;
  select * into l from licensing.licenses where user_id = p_user;
  if not found then
    raise exception 'no_license' using errcode = 'P0002';
  end if;
  update licensing.licenses set
      status = p_status, expires_at = p_expires_at, max_devices = p_max_devices,
      notes = nullif(left(coalesce(p_notes, ''), 500), '')
  where id = l.id;
  if l.expires_at is distinct from p_expires_at or l.max_devices <> p_max_devices then
    insert into licensing.events (user_id, license_id, kind, detail)
    values (p_user, l.id, 'admin',
            'expires ' || coalesce(to_char(p_expires_at at time zone 'UTC', 'YYYY-MM-DD'), 'never')
            || ', ' || p_max_devices || ' PC');
  end if;
  return (select to_jsonb(x) from licensing.licenses x where x.id = l.id);
end;
$$;
revoke all on function public.admin_set_license(uuid, text, timestamptz, int, text) from public, anon;
grant execute on function public.admin_set_license(uuid, text, timestamptz, int, text) to authenticated;

-- Frees the pilot's PCs (their next start asks to sign in again).
create or replace function public.admin_release_devices(p_user uuid) returns int
language plpgsql security definer set search_path = '' as $$
declare n int; lid uuid;
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  select id into lid from licensing.licenses where user_id = p_user;
  update licensing.devices set status = 'released', released_at = now()
  where license_id = lid and status = 'active';
  get diagnostics n = row_count;
  insert into licensing.events (user_id, license_id, kind, detail)
  values (p_user, lid, 'deactivate', 'released by admin (' || n || ')');
  return n;
end;
$$;
revoke all on function public.admin_release_devices(uuid) from public, anon;
grant execute on function public.admin_release_devices(uuid) to authenticated;

-- ------------------------------------------------------------------ dashboard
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
          'expiresAt', l.expires_at,
          'maxDevices', l.max_devices,
          'notes', l.notes,
          'signedUpAt', p.created_at,
          'lastSeenAt', greatest(p.last_seen_at, (select max(d.last_validated_at) from licensing.devices d where d.license_id = l.id)),
          'devices', coalesce((select jsonb_agg(jsonb_build_object(
                'name', d.device_name, 'version', d.app_version, 'status', d.status,
                'firstActivatedAt', d.first_activated_at, 'lastValidatedAt', d.last_validated_at)
              order by d.last_validated_at desc nulls last)
            from licensing.devices d where d.license_id = l.id), '[]'::jsonb),
          'stats', (select to_jsonb(s) - 'user_id' from fleet.pilot_stats s where s.user_id = p.user_id),
          'lastFlight', (select to_jsonb(f) - 'user_id' from fleet.flights f
                         where f.user_id = p.user_id order by f.started_at desc nulls last limit 1),
          'errors7d', (select coalesce(sum(e.count), 0) from fleet.errors e
                       where e.user_id = p.user_id and e.occurred_at > now() - interval '7 days')
        ) as row
        from licensing.profiles p
        left join licensing.licenses l on l.user_id = p.user_id
      ) t), '[]'::jsonb),
    'recentFlights', coalesce((
      select jsonb_agg(to_jsonb(x)) from (
        select f.*, p.email, p.display_name as name
        from fleet.flights f join licensing.profiles p on p.user_id = f.user_id
        order by f.started_at desc nulls last limit 10) x), '[]'::jsonb),
    'recentErrors', coalesce((
      select jsonb_agg(to_jsonb(x)) from (
        select e.occurred_at, e.target, e.message, e.count, e.app_version, p.email, p.display_name as name, e.user_id
        from fleet.errors e join licensing.profiles p on p.user_id = e.user_id
        order by e.occurred_at desc limit 25) x), '[]'::jsonb),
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

create or replace function public.admin_pilot(p_user uuid) returns jsonb
language plpgsql stable security definer set search_path = '' as $$
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  return jsonb_build_object(
    'profile', (select to_jsonb(p) from licensing.profiles p where p.user_id = p_user),
    'license', (select to_jsonb(l) from licensing.licenses l where l.user_id = p_user),
    'devices', coalesce((select jsonb_agg(to_jsonb(d) - 'device_hash' order by d.last_validated_at desc nulls last)
                         from licensing.devices d join licensing.licenses l on l.id = d.license_id
                         where l.user_id = p_user), '[]'::jsonb),
    'stats', (select to_jsonb(s) - 'user_id' from fleet.pilot_stats s where s.user_id = p_user),
    'flights', coalesce((select jsonb_agg(to_jsonb(f) - 'user_id' order by f.started_at desc nulls last)
                         from fleet.flights f where f.user_id = p_user), '[]'::jsonb),
    'addons', coalesce((select jsonb_agg(to_jsonb(a) - 'user_id' order by a.sim, a.kind, a.title)
                        from fleet.addons a where a.user_id = p_user), '[]'::jsonb),
    'errors', coalesce((select jsonb_agg(to_jsonb(x)) from (
                         select e.occurred_at, e.target, e.message, e.count, e.app_version
                         from fleet.errors e where e.user_id = p_user
                         order by e.occurred_at desc limit 300) x), '[]'::jsonb),
    'events', coalesce((select jsonb_agg(to_jsonb(x)) from (
                         select e.created_at, e.kind, e.detail, e.app_version, e.ip, d.device_name
                         from licensing.events e left join licensing.devices d on d.id = e.device_id
                         where e.user_id = p_user order by e.created_at desc limit 100) x), '[]'::jsonb)
  );
end;
$$;
revoke all on function public.admin_pilot(uuid) from public, anon;
grant execute on function public.admin_pilot(uuid) to authenticated;
