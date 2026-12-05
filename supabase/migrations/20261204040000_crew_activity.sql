-- Friends' activity panel (04/12): for each accepted friend, whether he is
-- online and flying right now (from his live status) and his latest finished
-- flight (from his fleet summary). Only accepted friends are returned; a
-- pilot never sees anyone else's data through this function.

create or replace function public.crew_activity() returns jsonb
language plpgsql stable security definer set search_path = '' as $$
declare
  uid uuid := auth.uid();
begin
  if uid is null or not licensing.has_active_license() then
    raise exception 'license_required' using errcode = '42501';
  end if;
  return coalesce((
    select jsonb_agg(jsonb_build_object(
             'identity', coalesce(p.crew_identity, p.user_id::text),
             'name', coalesce(p.pilot_name, p.display_name),
             'seenAt', l.updated_at,
             'online', coalesce(l.updated_at > now() - interval '3 minutes', false),
             'live', case when l.flying and l.updated_at > now() - interval '3 minutes' then
                 jsonb_build_object(
                   'lat', l.lat, 'lon', l.lon, 'altFt', l.alt_ft, 'gsKt', l.gs_kt,
                   'heading', l.heading, 'onGround', l.on_ground, 'phase', l.phase,
                   'aircraft', l.aircraft, 'registration', l.registration,
                   'airline', l.airline, 'callsign', l.callsign,
                   'flightNumber', l.flight_number, 'originIcao', l.origin_icao,
                   'destinationIcao', l.destination_icao, 'startedAt', l.started_at,
                   'distanceNm', l.distance_nm, 'track', l.track)
               else null end,
             'lastFlight', (
               select jsonb_build_object(
                        'startedAt', fl.started_at, 'endedAt', fl.ended_at,
                        'originIcao', fl.origin_icao, 'destinationIcao', fl.destination_icao,
                        'aircraft', fl.aircraft, 'registration', fl.registration,
                        'airline', fl.airline, 'flightNumber', fl.flight_number,
                        'flightTimeS', fl.flight_time_s, 'distanceNm', fl.distance_nm,
                        'landingFpm', fl.landing_fpm, 'scoreGrade', fl.score_grade)
                 from fleet.flights fl
                where fl.user_id = p.user_id and fl.ended_at is not null
                order by fl.ended_at desc
                limit 1))
           order by coalesce(p.pilot_name, p.display_name))
      from licensing.friendships f
      join licensing.profiles p on p.user_id = case when f.a = uid then f.b else f.a end
      left join fleet.live l on l.user_id = p.user_id
     where f.status = 'accepted' and uid in (f.a, f.b)), '[]'::jsonb);
end;
$$;

revoke all on function public.crew_activity() from public, anon;
grant execute on function public.crew_activity() to authenticated;
