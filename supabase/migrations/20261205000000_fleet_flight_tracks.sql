-- (05/12) Flown route per flight: the gate-to-gate track the admin website
-- draws on the flight's detail map.
--
-- · SimFleet already sends each finished flight in `fleet_report`; this adds
--   an optional `track` ([[lat, lon], …], downsampled) to each one.
-- · The points live in their own `fleet.flight_tracks` table (one row per
--   flight) so `fleet.flights` stays small, and are read on demand through
--   `public.admin_flight_track` when a flight's detail opens.

create table if not exists fleet.flight_tracks (
  user_id  uuid   not null references auth.users (id) on delete cascade,
  local_id bigint not null,                 -- the flight's id in the pilot's SimFleet
  track    jsonb  not null,                 -- [[lat, lon], …]
  primary key (user_id, local_id)
);
alter table fleet.flight_tracks enable row level security;
-- No policies: read only through the security-definer functions below.

-- ------------------------------------------------------------------ SimFleet → server
-- Replaces the previous version to also store each flight's track, when sent.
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

  -- Flown routes: only for flights that sent one (>= 2 points). The whole set
  -- is replaced, like the flights themselves.
  delete from fleet.flight_tracks where user_id = uid;
  insert into fleet.flight_tracks (user_id, local_id, track)
  select uid, (f ->> 'localId')::bigint, f -> 'track'
  from jsonb_array_elements(payload -> 'flights') f
  where f ->> 'localId' is not null
    and jsonb_typeof(f -> 'track') = 'array'
    and jsonb_array_length(f -> 'track') >= 2
  on conflict (user_id, local_id) do nothing;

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
-- The flown route of one flight, as [[lat, lon], …]; null when none was sent.
create or replace function public.admin_flight_track(p_user uuid, p_local bigint) returns jsonb
language plpgsql stable security definer set search_path = '' as $$
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  return (select track from fleet.flight_tracks where user_id = p_user and local_id = p_local);
end;
$$;
revoke all on function public.admin_flight_track(uuid, bigint) from public, anon;
grant execute on function public.admin_flight_track(uuid, bigint) to authenticated;
