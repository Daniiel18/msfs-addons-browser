-- (29/11) Live flight tracking and presence for the admin website: while
-- SimFleet is open it pushes its current state (whether a flight is in
-- progress, the position, the traced route, aircraft, squawk, phase, and the
-- screen the pilot is on). One row per pilot, overwritten each push.
--
-- Written only through public.fleet_live(payload) by a signed-in user with an
-- active licence; read only through public.admin_live() / admin_pilot_live()
-- by an admin (fleet.admins).

create table if not exists fleet.live (
  user_id      uuid primary key references auth.users (id) on delete cascade,
  updated_at   timestamptz not null default now(),
  flying       boolean not null default false,
  view         text,                         -- the screen the pilot is on
  sim          text,
  lat          double precision,
  lon          double precision,
  alt_ft       int,
  gs_kt        int,
  heading      int,
  on_ground    boolean,
  phase        text,
  squawk       int,
  aircraft     text,
  registration text,
  airline      text,
  callsign     text,
  flight_number text,
  origin_icao  text,
  destination_icao text,
  gate         text,
  distance_nm  int,
  started_at   timestamptz,
  track        jsonb                          -- [[lat,lon], …] downsampled
);
alter table fleet.live enable row level security;

-- ------------------------------------------------------------------ SimFleet → server
-- payload: { "flying": bool, "view": "...", "sim": "2024",
--            "flight": { "lat":…, "lon":…, "altFt":…, "gsKt":…, "heading":…,
--                        "onGround":…, "phase":"…", "squawk":…, "aircraft":"…",
--                        "registration":"…", "airline":"…", "callsign":"…",
--                        "flightNumber":"…", "originIcao":"…", "destinationIcao":"…",
--                        "gate":"…", "distanceNm":…, "startedAt":"…" },
--            "track": [[lat,lon], …] }   -- flight and track omitted when not flying
create or replace function public.fleet_live(payload jsonb) returns void
language plpgsql security definer set search_path = '' as $$
declare
  uid uuid := auth.uid();
  f jsonb := payload -> 'flight';
  flying boolean := coalesce((payload ->> 'flying')::boolean, false);
begin
  if uid is null or not licensing.has_active_license() then
    raise exception 'license_required' using errcode = '42501';
  end if;
  if jsonb_array_length(coalesce(payload -> 'track', '[]'::jsonb)) > 2000 then
    raise exception 'too_large' using errcode = '54000';
  end if;
  insert into fleet.live as l (user_id, updated_at, flying, view, sim, lat, lon, alt_ft, gs_kt,
      heading, on_ground, phase, squawk, aircraft, registration, airline, callsign, flight_number,
      origin_icao, destination_icao, gate, distance_nm, started_at, track)
  values (uid, now(), flying, left(payload ->> 'view', 48), left(payload ->> 'sim', 16),
      (f ->> 'lat')::double precision, (f ->> 'lon')::double precision, (f ->> 'altFt')::int,
      (f ->> 'gsKt')::int, (f ->> 'heading')::int, (f ->> 'onGround')::boolean, left(f ->> 'phase', 24),
      (f ->> 'squawk')::int, left(f ->> 'aircraft', 160), left(f ->> 'registration', 16),
      left(f ->> 'airline', 64), left(f ->> 'callsign', 16), left(f ->> 'flightNumber', 16),
      left(f ->> 'originIcao', 8), left(f ->> 'destinationIcao', 8), left(f ->> 'gate', 24),
      (f ->> 'distanceNm')::int, (f ->> 'startedAt')::timestamptz,
      case when flying then payload -> 'track' else null end)
  on conflict (user_id) do update set
      updated_at = now(), flying = excluded.flying, view = excluded.view, sim = excluded.sim,
      lat = excluded.lat, lon = excluded.lon, alt_ft = excluded.alt_ft, gs_kt = excluded.gs_kt,
      heading = excluded.heading, on_ground = excluded.on_ground, phase = excluded.phase,
      squawk = excluded.squawk, aircraft = excluded.aircraft, registration = excluded.registration,
      airline = excluded.airline, callsign = excluded.callsign, flight_number = excluded.flight_number,
      origin_icao = excluded.origin_icao, destination_icao = excluded.destination_icao,
      gate = excluded.gate, distance_nm = excluded.distance_nm, started_at = excluded.started_at,
      track = excluded.track;
end;
$$;
revoke all on function public.fleet_live(jsonb) from public, anon;
grant execute on function public.fleet_live(jsonb) to authenticated;

-- ------------------------------------------------------------------ website
-- Everyone whose SimFleet pinged in the last 3 minutes: who is online and who
-- is flying, with the full live state and traced route.
create or replace function public.admin_live() returns jsonb
language plpgsql stable security definer set search_path = '' as $$
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  return jsonb_build_object(
    'now', now(),
    'pilots', coalesce((
      select jsonb_agg(jsonb_build_object(
        'userId', l.user_id,
        'email', p.email,
        'name', p.display_name,
        'updatedAt', l.updated_at,
        'flying', l.flying,
        'view', l.view,
        'sim', l.sim,
        'lat', l.lat, 'lon', l.lon, 'altFt', l.alt_ft, 'gsKt', l.gs_kt, 'heading', l.heading,
        'onGround', l.on_ground, 'phase', l.phase, 'squawk', l.squawk,
        'aircraft', l.aircraft, 'registration', l.registration, 'airline', l.airline,
        'callsign', l.callsign, 'flightNumber', l.flight_number,
        'originIcao', l.origin_icao, 'destinationIcao', l.destination_icao, 'gate', l.gate,
        'distanceNm', l.distance_nm, 'startedAt', l.started_at, 'track', l.track)
        order by l.flying desc, l.updated_at desc)
      from fleet.live l join licensing.profiles p on p.user_id = l.user_id
      where l.updated_at > now() - interval '3 minutes'), '[]'::jsonb)
  );
end;
$$;
revoke all on function public.admin_live() from public, anon;
grant execute on function public.admin_live() to authenticated;

-- The pilot's live row, for the pilot page.
create or replace function public.admin_pilot_live(p_user uuid) returns jsonb
language plpgsql stable security definer set search_path = '' as $$
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  return coalesce((select to_jsonb(l) from fleet.live l where l.user_id = p_user), 'null'::jsonb);
end;
$$;
revoke all on function public.admin_pilot_live(uuid) from public, anon;
grant execute on function public.admin_pilot_live(uuid) to authenticated;

-- The dashboard also reports the freshest «app running» time and the flying
-- flag, so «En uso ahora» is reliable (the live ping beats every ~60 s).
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
          'lastSeenAt', greatest(p.last_seen_at,
            (select max(d.last_validated_at) from licensing.devices d where d.license_id = l.id),
            (select lv.updated_at from fleet.live lv where lv.user_id = p.user_id)),
          'flying', coalesce((select lv.flying and lv.updated_at > now() - interval '3 minutes'
                              from fleet.live lv where lv.user_id = p.user_id), false),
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
