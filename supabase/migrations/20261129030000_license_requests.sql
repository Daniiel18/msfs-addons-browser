-- (29/11) Licence requests: when SimFleet is blocked, the pilot presses
-- "Solicitar licencia nuevamente" and it reaches the owner's admin website.
-- Also stores each pilot's language so the licence e-mails are sent in it.

alter table licensing.profiles add column if not exists locale text;

create table if not exists fleet.license_requests (
  id         bigint generated always as identity primary key,
  user_id    uuid not null references auth.users (id) on delete cascade,
  created_at timestamptz not null default now(),
  note       text,
  app_version text,
  handled_at timestamptz
);
create index if not exists license_requests_open_idx on fleet.license_requests (created_at desc) where handled_at is null;
alter table fleet.license_requests enable row level security;

-- Any signed-in user may ask — even without an active licence, since a blocked
-- pilot is exactly who needs it. One open request per user per hour.
create or replace function public.request_license(p_note text, p_app_version text) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare uid uuid := auth.uid();
begin
  if uid is null then
    raise exception 'not_signed_in' using errcode = '42501';
  end if;
  if exists (select 1 from fleet.license_requests r
             where r.user_id = uid and r.handled_at is null and r.created_at > now() - interval '1 hour') then
    return jsonb_build_object('ok', true, 'already', true);
  end if;
  insert into fleet.license_requests (user_id, note, app_version)
  values (uid, left(p_note, 500), left(p_app_version, 32));
  insert into licensing.events (user_id, kind, detail, app_version)
  values (uid, 'request', left(p_note, 200), left(p_app_version, 32));
  return jsonb_build_object('ok', true, 'already', false);
end;
$$;
revoke all on function public.request_license(text, text) from public, anon;
grant execute on function public.request_license(text, text) to authenticated;

-- The open requests, for the website.
create or replace function public.admin_requests() returns jsonb
language plpgsql stable security definer set search_path = '' as $$
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  return coalesce((
    select jsonb_agg(jsonb_build_object(
      'id', r.id, 'userId', r.user_id, 'email', p.email, 'name', p.display_name,
      'createdAt', r.created_at, 'note', r.note, 'appVersion', r.app_version,
      'status', l.status)
      order by r.created_at desc)
    from fleet.license_requests r
    join licensing.profiles p on p.user_id = r.user_id
    left join licensing.licenses l on l.user_id = r.user_id
    where r.handled_at is null), '[]'::jsonb);
end;
$$;
revoke all on function public.admin_requests() from public, anon;
grant execute on function public.admin_requests() to authenticated;

-- Setting a licence marks that pilot's open requests as handled.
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
  update fleet.license_requests set handled_at = now() where user_id = p_user and handled_at is null;
  return (select to_jsonb(x) from licensing.licenses x where x.id = l.id);
end;
$$;
revoke all on function public.admin_set_license(uuid, text, timestamptz, int, text) from public, anon;
grant execute on function public.admin_set_license(uuid, text, timestamptz, int, text) to authenticated;

-- The live ping also records the pilot's language (for the e-mails).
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
end;
$$;
revoke all on function public.fleet_live(jsonb) from public, anon;
grant execute on function public.fleet_live(jsonb) to authenticated;
