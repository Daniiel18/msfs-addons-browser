-- (04/12) The pilot's navigation through the app (which screens they open),
-- so the admin website's "Activity" shows real interactions, not licence
-- re-checks. Sent with the live ping. Also removes the re-check event noise.

create table if not exists fleet.nav (
  user_id uuid not null references auth.users (id) on delete cascade,
  at      timestamptz not null,
  view    text not null,
  primary key (user_id, at)
);
create index if not exists nav_recent_idx on fleet.nav (user_id, at desc);
alter table fleet.nav enable row level security;

-- fleet_live now also stores the navigation entries from payload.nav.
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
  if jsonb_array_length(coalesce(payload -> 'track', '[]'::jsonb)) > 2000
     or jsonb_array_length(coalesce(payload -> 'nav', '[]'::jsonb)) > 200 then
    raise exception 'too_large' using errcode = '54000';
  end if;
  if payload ? 'locale' then
    update licensing.profiles set locale = left(payload ->> 'locale', 8) where user_id = uid;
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

  if jsonb_typeof(payload -> 'nav') = 'array' then
    insert into fleet.nav (user_id, at, view)
    select uid, (e ->> 'at')::timestamptz, left(e ->> 'view', 48)
    from jsonb_array_elements(payload -> 'nav') e
    where coalesce(e ->> 'view', '') <> '' and e ->> 'at' is not null
    on conflict (user_id, at) do nothing;
    delete from fleet.nav where user_id = uid and at < (
      select min(at) from (select at from fleet.nav where user_id = uid order by at desc limit 1000) t);
  end if;
end;
$$;
revoke all on function public.fleet_live(jsonb) from public, anon;
grant execute on function public.fleet_live(jsonb) to authenticated;

-- admin_pilot gains the recent navigation.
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
    'nav', coalesce((select jsonb_agg(jsonb_build_object('at', n.at, 'view', n.view) order by n.at desc)
                     from (select at, view from fleet.nav where user_id = p_user order by at desc limit 200) n), '[]'::jsonb),
    'events', coalesce((select jsonb_agg(to_jsonb(x)) from (
                         select e.created_at, e.kind, e.detail, e.app_version, e.ip, d.device_name
                         from licensing.events e left join licensing.devices d on d.id = e.device_id
                         where e.user_id = p_user and e.kind <> 'validate'
                         order by e.created_at desc limit 100) x), '[]'::jsonb)
  );
end;
$$;
revoke all on function public.admin_pilot(uuid) from public, anon;
grant execute on function public.admin_pilot(uuid) to authenticated;

-- Clean up the re-check event noise already stored (they ran every minute).
delete from licensing.events where kind = 'validate';
