-- Crew VS results, pilot avatars and the live channels answer only signed-in
-- users with an active licence (audit finding S4: with the public anon key
-- anyone could read and write them, and listen to the crew's live positions).
--
-- APPLY WHEN THE RELEASE WITH LICENSING IS PUBLISHED: older apps use the anon
-- key and lose Crew VS and avatars once this runs. The `*_test` tables used by
-- the test environment stay open.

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
grant usage on schema licensing to authenticated;

-- ------------------------------------------------------------------ vs_results
drop policy if exists "vs_results anon select" on public.vs_results;
drop policy if exists "vs_results anon insert" on public.vs_results;
drop policy if exists "vs_results anon update" on public.vs_results;
alter table public.vs_results enable row level security;
create policy "licensed read" on public.vs_results
  for select to authenticated using (licensing.has_active_license());
create policy "licensed insert" on public.vs_results
  for insert to authenticated with check (licensing.has_active_license());
create policy "licensed update" on public.vs_results
  for update to authenticated using (licensing.has_active_license()) with check (licensing.has_active_license());

-- ------------------------------------------------------------------ pilot_avatars
drop policy if exists "anon all" on public.pilot_avatars;
alter table public.pilot_avatars enable row level security;
create policy "licensed read" on public.pilot_avatars
  for select to authenticated using (licensing.has_active_license());
create policy "licensed write" on public.pilot_avatars
  for insert to authenticated with check (licensing.has_active_license());
create policy "licensed update" on public.pilot_avatars
  for update to authenticated using (licensing.has_active_license()) with check (licensing.has_active_license());

-- ------------------------------------------------------------------ live channels
-- Private Realtime channels (the app joins them with `private: true`): only
-- licensed users may listen or send presence and broadcasts.
drop policy if exists "licensed listen" on realtime.messages;
create policy "licensed listen" on realtime.messages
  for select to authenticated using (licensing.has_active_license());
drop policy if exists "licensed send" on realtime.messages;
create policy "licensed send" on realtime.messages
  for insert to authenticated with check (licensing.has_active_license());
