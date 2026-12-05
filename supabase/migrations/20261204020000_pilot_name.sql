-- (04/12) Pilot name: what SimFleet calls each pilot ("Captain <name>").
--
-- The pilot picks it the first time SimFleet starts after signing in; left
-- empty, it is the Google account's name. It can be changed later from the
-- app. `pilot_name` is null until the pilot chose one; `display_name` (what
-- the admin website shows) follows it, so the website needs no change.

alter table licensing.profiles add column if not exists pilot_name text;

-- The signed-in pilot's name and the Google name to suggest.
create or replace function public.pilot_name_get() returns jsonb
language plpgsql stable security definer set search_path = '' as $$
declare
  uid uuid := auth.uid();
  result jsonb;
begin
  if uid is null then
    raise exception 'signed_out' using errcode = '42501';
  end if;
  select jsonb_build_object(
           'pilotName', p.pilot_name,
           'googleName', coalesce(u.raw_user_meta_data ->> 'full_name', u.raw_user_meta_data ->> 'name'))
    into result
    from auth.users u
    left join licensing.profiles p on p.user_id = u.id
   where u.id = uid;
  return coalesce(result, '{}'::jsonb);
end;
$$;

-- Sets the signed-in pilot's name (1–40 characters after trimming).
create or replace function public.pilot_name_set(p_name text) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare
  uid uuid := auth.uid();
  clean text := btrim(regexp_replace(coalesce(p_name, ''), '\s+', ' ', 'g'));
begin
  if uid is null then
    raise exception 'signed_out' using errcode = '42501';
  end if;
  if char_length(clean) < 1 or char_length(clean) > 40 then
    raise exception 'bad_name' using errcode = '22023';
  end if;
  update licensing.profiles
     set pilot_name = clean, display_name = clean
   where user_id = uid;
  return jsonb_build_object('pilotName', clean);
end;
$$;

revoke all on function public.pilot_name_get() from public, anon;
grant execute on function public.pilot_name_get() to authenticated;
revoke all on function public.pilot_name_set(text) from public, anon;
grant execute on function public.pilot_name_set(text) to authenticated;
