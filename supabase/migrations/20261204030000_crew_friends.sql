-- (04/12) Crew VS between friends.
--
-- Until now Crew VS, the live presence and the shared avatars were for two
-- fixed pilots ("daniel" and "hector"). Now every pilot has a crew identity
-- and a friend code; two pilots become friends when one adds the other's code
-- and the other accepts. Only friends see each other:
--
--   · vs_results / pilot_avatars: a pilot reads his own rows and his friends',
--     and writes only his own.
--   · Realtime: each pilot announces himself on `…vs-crew-<identity>` (only he
--     sends there, only his friends listen); a live duel runs on
--     `…vs-<date>-<origin>-<dest>~<a>~<b>`, open only to that pair.
--   · The two original pilots keep their identities ("daniel", "hector": their
--     duel history and avatars use them), become friends here, and their
--     older apps keep working on the old shared channels.
--
-- The test environment's `*_test` tables stay open; its channels
-- (`simfleet-test-vs-…`) follow the same rules as the real ones.

-- ------------------------------------------------------------------ identity
alter table licensing.profiles add column if not exists crew_identity text;
alter table licensing.profiles add column if not exists friend_code text;
create unique index if not exists profiles_crew_identity_key on licensing.profiles (crew_identity);
create unique index if not exists profiles_friend_code_key on licensing.profiles (friend_code);

-- The original two pilots, found by the same e-mail hashes the app uses
-- (`src-tauri/src/owner_ids.rs`): the owner's active account is "daniel",
-- the other account allowed to sync is "hector". No address is written here.
update licensing.profiles p
   set crew_identity = case encode(sha256(convert_to(lower(btrim(p.email)), 'UTF8')), 'hex')
         when 'e556446ffdc7dda7b2b6c764e5792bf1a5c106b5433aeada09aaf5698fbc8220' then 'daniel'
         else 'hector' end
 where p.crew_identity is null
   and encode(sha256(convert_to(lower(btrim(p.email)), 'UTF8')), 'hex') in (
     'e556446ffdc7dda7b2b6c764e5792bf1a5c106b5433aeada09aaf5698fbc8220',
     '49ea667c377c19574300ebe1945be5c0afd3aee066a48a0f712164537a6bf5a6');

-- The signed-in pilot's crew identity (his account id unless he is one of
-- the original two).
create or replace function licensing.my_identity() returns text
language sql stable security definer set search_path = '' as $$
  select coalesce(p.crew_identity, auth.uid()::text)
    from licensing.profiles p where p.user_id = auth.uid();
$$;

-- ------------------------------------------------------------------ friends
create table if not exists licensing.friendships (
  a            uuid not null references auth.users (id) on delete cascade,
  b            uuid not null references auth.users (id) on delete cascade,
  requested_by uuid not null references auth.users (id) on delete cascade,
  status       text not null default 'pending' check (status in ('pending', 'accepted')),
  created_at   timestamptz not null default now(),
  accepted_at  timestamptz,
  primary key (a, b),
  check (a < b)
);
alter table licensing.friendships enable row level security;
revoke all on licensing.friendships from public, anon, authenticated;

-- Identities the signed-in pilot may see: his own and his accepted friends'.
create or replace function licensing.my_crew() returns text[]
language sql stable security definer set search_path = '' as $$
  select array_append(
           coalesce(array_agg(coalesce(p.crew_identity, p.user_id::text)), '{}'::text[]),
           licensing.my_identity())
    from licensing.friendships f
    join licensing.profiles p
      on p.user_id = case when f.a = auth.uid() then f.b else f.a end
   where f.status = 'accepted' and auth.uid() in (f.a, f.b);
$$;

revoke all on function licensing.my_identity() from public, anon;
revoke all on function licensing.my_crew() from public, anon;
grant execute on function licensing.my_identity() to authenticated;
grant execute on function licensing.my_crew() to authenticated;

-- The original two pilots start as friends.
insert into licensing.friendships (a, b, requested_by, status, accepted_at)
select least(d.user_id, h.user_id), greatest(d.user_id, h.user_id), d.user_id, 'accepted', now()
  from licensing.profiles d, licensing.profiles h
 where d.crew_identity = 'daniel' and h.crew_identity = 'hector'
on conflict (a, b) do update set status = 'accepted', accepted_at = coalesce(licensing.friendships.accepted_at, now());

-- A friend code that is easy to read aloud (no 0/O, 1/I/L).
create or replace function licensing.new_friend_code() returns text
language plpgsql volatile set search_path = '' as $$
declare
  alphabet constant text := 'ABCDEFGHJKMNPQRSTUVWXYZ23456789';
  code text;
begin
  loop
    code := '';
    for i in 1..8 loop
      code := code || substr(alphabet, 1 + floor(random() * length(alphabet))::int, 1);
    end loop;
    exit when not exists (select 1 from licensing.profiles where friend_code = code);
  end loop;
  return code;
end;
$$;

-- The pilot's crew: identity, friend code and friends (accepted and
-- pending, both ways).
create or replace function public.crew_get() returns jsonb
language plpgsql security definer set search_path = '' as $$
declare
  uid uuid := auth.uid();
  code text;
begin
  if uid is null or not licensing.has_active_license() then
    raise exception 'license_required' using errcode = '42501';
  end if;
  select friend_code into code from licensing.profiles where user_id = uid;
  if code is null then
    code := licensing.new_friend_code();
    update licensing.profiles set friend_code = code where user_id = uid;
  end if;
  return jsonb_build_object(
    'identity', licensing.my_identity(),
    'code', code,
    'friends', coalesce((
      select jsonb_agg(jsonb_build_object(
               'identity', coalesce(p.crew_identity, p.user_id::text),
               'name', coalesce(p.pilot_name, p.display_name),
               'status', case when f.status = 'accepted' then 'accepted'
                              when f.requested_by = uid then 'outgoing'
                              else 'incoming' end,
               'since', coalesce(f.accepted_at, f.created_at))
             order by f.status, coalesce(p.pilot_name, p.display_name))
        from licensing.friendships f
        join licensing.profiles p on p.user_id = case when f.a = uid then f.b else f.a end
       where uid in (f.a, f.b)), '[]'::jsonb));
end;
$$;

-- Adds a friend by his code. When he had already asked for us, both are
-- friends at once. Errors: not_found, self.
create or replace function public.crew_add(p_code text) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare
  uid uuid := auth.uid();
  other uuid;
  existing licensing.friendships;
begin
  if uid is null or not licensing.has_active_license() then
    raise exception 'license_required' using errcode = '42501';
  end if;
  select user_id into other from licensing.profiles
   where friend_code = upper(regexp_replace(coalesce(p_code, ''), '[^A-Za-z0-9]', '', 'g'));
  if other is null then
    raise exception 'not_found' using errcode = 'P0002';
  end if;
  if other = uid then
    raise exception 'self' using errcode = '22023';
  end if;
  select * into existing from licensing.friendships where a = least(uid, other) and b = greatest(uid, other);
  if existing.a is null then
    insert into licensing.friendships (a, b, requested_by)
    values (least(uid, other), greatest(uid, other), uid);
    return jsonb_build_object('status', 'outgoing');
  end if;
  if existing.status = 'pending' and existing.requested_by <> uid then
    update licensing.friendships set status = 'accepted', accepted_at = now()
     where a = existing.a and b = existing.b;
    return jsonb_build_object('status', 'accepted');
  end if;
  return jsonb_build_object('status', case when existing.status = 'accepted' then 'accepted' else 'outgoing' end);
end;
$$;

-- Accepts or turns down a request that reached the pilot.
create or replace function public.crew_respond(p_identity text, p_accept boolean) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare
  uid uuid := auth.uid();
  other uuid;
begin
  if uid is null or not licensing.has_active_license() then
    raise exception 'license_required' using errcode = '42501';
  end if;
  select user_id into other from licensing.profiles
   where coalesce(crew_identity, user_id::text) = p_identity;
  if other is null then
    raise exception 'not_found' using errcode = 'P0002';
  end if;
  if p_accept then
    update licensing.friendships set status = 'accepted', accepted_at = now()
     where a = least(uid, other) and b = greatest(uid, other)
       and status = 'pending' and requested_by = other;
  else
    delete from licensing.friendships
     where a = least(uid, other) and b = greatest(uid, other)
       and status = 'pending' and requested_by = other;
  end if;
  return public.crew_get();
end;
$$;

-- Removes a friend (or withdraws a request), both ways.
create or replace function public.crew_remove(p_identity text) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare
  uid uuid := auth.uid();
  other uuid;
begin
  if uid is null or not licensing.has_active_license() then
    raise exception 'license_required' using errcode = '42501';
  end if;
  select user_id into other from licensing.profiles
   where coalesce(crew_identity, user_id::text) = p_identity;
  if other is not null then
    delete from licensing.friendships where a = least(uid, other) and b = greatest(uid, other);
  end if;
  return public.crew_get();
end;
$$;

revoke all on function licensing.new_friend_code() from public, anon, authenticated;
revoke all on function public.crew_get() from public, anon;
revoke all on function public.crew_add(text) from public, anon;
revoke all on function public.crew_respond(text, boolean) from public, anon;
revoke all on function public.crew_remove(text) from public, anon;
grant execute on function public.crew_get() to authenticated;
grant execute on function public.crew_add(text) to authenticated;
grant execute on function public.crew_respond(text, boolean) to authenticated;
grant execute on function public.crew_remove(text) to authenticated;

-- ------------------------------------------------------------------ vs_results
drop policy if exists "licensed read" on public.vs_results;
drop policy if exists "licensed insert" on public.vs_results;
drop policy if exists "licensed update" on public.vs_results;
create policy "crew read" on public.vs_results
  for select to authenticated
  using (licensing.has_active_license() and identity = any (licensing.my_crew()));
create policy "own insert" on public.vs_results
  for insert to authenticated
  with check (licensing.has_active_license() and identity = licensing.my_identity());
create policy "own update" on public.vs_results
  for update to authenticated
  using (licensing.has_active_license() and identity = licensing.my_identity())
  with check (licensing.has_active_license() and identity = licensing.my_identity());

-- ------------------------------------------------------------------ pilot_avatars
drop policy if exists "licensed read" on public.pilot_avatars;
drop policy if exists "licensed write" on public.pilot_avatars;
drop policy if exists "licensed update" on public.pilot_avatars;
create policy "crew read" on public.pilot_avatars
  for select to authenticated
  using (licensing.has_active_license() and identity = any (licensing.my_crew()));
create policy "own insert" on public.pilot_avatars
  for insert to authenticated
  with check (licensing.has_active_license() and identity = licensing.my_identity());
create policy "own update" on public.pilot_avatars
  for update to authenticated
  using (licensing.has_active_license() and identity = licensing.my_identity())
  with check (licensing.has_active_license() and identity = licensing.my_identity());

-- ------------------------------------------------------------------ live channels
-- May the signed-in pilot listen to (or send on) this Realtime topic?
create or replace function licensing.can_use_topic(topic text, sending boolean) returns boolean
language plpgsql stable security definer set search_path = '' as $$
declare
  me text;
  base text;
  who text;
  pair_a text;
  pair_b text;
begin
  if not licensing.has_active_license() then
    return false;
  end if;
  if topic !~ '^simfleet-(test-)?vs-' then
    return false;
  end if;
  me := licensing.my_identity();
  base := regexp_replace(topic, '^simfleet-(test-)?vs-', '');
  -- A pilot's own channel: he alone sends, his friends listen.
  if base like 'crew-%' then
    who := substr(base, 6);
    if sending then
      return who = me;
    end if;
    return who = any (licensing.my_crew());
  end if;
  -- A live duel between two friends.
  if position('~' in base) > 0 then
    pair_a := split_part(base, '~', 2);
    pair_b := split_part(base, '~', 3);
    if me = pair_a then
      return pair_b = any (licensing.my_crew());
    elsif me = pair_b then
      return pair_a = any (licensing.my_crew());
    end if;
    return false;
  end if;
  -- The old shared channels (presence, duel by route), only for the
  -- original two pilots, so their older apps keep working.
  return me in ('daniel', 'hector');
end;
$$;
revoke all on function licensing.can_use_topic(text, boolean) from public, anon;
grant execute on function licensing.can_use_topic(text, boolean) to authenticated;

drop policy if exists "licensed listen" on realtime.messages;
drop policy if exists "licensed send" on realtime.messages;
create policy "crew listen" on realtime.messages
  for select to authenticated using (licensing.can_use_topic(realtime.topic(), false));
create policy "crew send" on realtime.messages
  for insert to authenticated with check (licensing.can_use_topic(realtime.topic(), true));
