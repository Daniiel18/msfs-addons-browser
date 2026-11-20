-- (v6.2.3) ASYNCHRONOUS Crew VS — results kept per flight and pilot.
--
-- Realtime (presence/broadcast) only works while Daniel and Héctor are online
-- AT THE SAME TIME. This table keeps each pilot's result (FPM, actual aircraft)
-- per flight (channel = date-origin-destination), so the rival's result shows
-- EVEN IF they are not online together: one flies, leaves the sim, and the
-- other sees it later.
--
-- Run ONCE in SimFleet's Supabase project:
--   Dashboard → SQL Editor → paste and Run.
-- While the table does not exist, Crew VS keeps working with realtime +
-- localStorage (the code fails silently); the table adds the asynchronous mode.

create table if not exists public.vs_results (
  channel       text not null,           -- simfleet-vs-<fecha>-<origen>-<destino>
  identity      text not null,           -- "daniel" | "hector"
  name          text,
  callsign      text,
  fpm           integer,                 -- NULL hasta aterrizar
  grade         text,                    -- "butter" | "acceptable" | "hard"
  registration  text,                    -- matrícula real del sim
  aircraft_type text,
  airline       text,
  updated_at    timestamptz not null default now(),
  primary key (channel, identity)
);

alter table public.vs_results enable row level security;

-- A two-person private app with the anon key embedded: anonymous reads and
-- writes are allowed. (To harden it later, tie rows to the identity.)
drop policy if exists "vs_results anon select" on public.vs_results;
drop policy if exists "vs_results anon insert" on public.vs_results;
drop policy if exists "vs_results anon update" on public.vs_results;

create policy "vs_results anon select" on public.vs_results
  for select using (true);
create policy "vs_results anon insert" on public.vs_results
  for insert with check (true);
create policy "vs_results anon update" on public.vs_results
  for update using (true) with check (true);

-- (v8.3) Flight metrics for a finished Crew VS (top altitude and speed,
-- distance). Optional: older versions of the app don't send them.
alter table public.vs_results
  add column if not exists max_alt_ft  integer,
  add column if not exists max_gs_kt   integer,
  add column if not exists distance_nm integer;
