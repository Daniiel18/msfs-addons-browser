-- (04/12) In-app problem reports (#23).
--
-- · SimFleet sends a report to the `report-issue` Edge Function with the
--   pilot's licence session. The function stores it here (service role) and
--   opens a public GitHub issue with the summary only.
-- · The logs, the context and the screenshots stay private: only the owner's
--   admin website reads them, through `public.admin_*` (fleet.admins).
-- · The owner answers from the admin website (`fleet.bug_report_replies`);
--   the pilot reads the answers in SimFleet. The owner can also log a report by hand
--   (`source = 'manual'`, no pilot) and move it through open → in progress →
--   done. Reports from SimFleet's test environment are marked `is_test` and
--   never reach GitHub.

create table if not exists fleet.bug_reports (
  id            bigint generated always as identity primary key,
  code          text not null unique,            -- shown to the pilot and in the issue
  user_id       uuid references auth.users (id) on delete cascade, -- null: logged by hand
  source        text not null default 'app' check (source in ('app', 'manual')),
  reporter      text,                            -- manual reports: who told it (free text)
  is_test       boolean not null default false,  -- sent from SimFleet's test environment
  status        text not null default 'open' check (status in ('open', 'in_progress', 'done')),
  kind          text not null check (kind in ('bug', 'feature', 'feedback')),
  area          text,                            -- screen / module the report is about
  title         text not null,
  description   text not null,
  steps         text,
  expected      text,
  actual        text,
  app_version   text,
  context       jsonb not null default '{}'::jsonb, -- system, screen, navigation, flight, errors
  logs          text,                            -- SimFleet log tail, personal data removed
  issue_number  int,
  issue_url     text,
  issue_error   text,                            -- why the issue could not be opened (yet)
  created_at    timestamptz not null default now(),
  updated_at    timestamptz not null default now()
);
create index if not exists bug_reports_recent_idx on fleet.bug_reports (created_at desc);
create index if not exists bug_reports_user_idx on fleet.bug_reports (user_id, created_at desc);

create table if not exists fleet.bug_report_files (
  report_id  bigint not null references fleet.bug_reports (id) on delete cascade,
  position   int not null,
  name       text,
  mime       text not null,
  data       bytea not null,
  primary key (report_id, position)
);

-- The owner's answers, shown to the pilot in SimFleet.
create table if not exists fleet.bug_report_replies (
  id         bigint generated always as identity primary key,
  report_id  bigint not null references fleet.bug_reports (id) on delete cascade,
  body       text not null,
  created_at timestamptz not null default now(),
  seen_at    timestamptz                       -- when the pilot read it in SimFleet
);
create index if not exists bug_report_replies_report_idx on fleet.bug_report_replies (report_id, created_at);

alter table fleet.bug_reports        enable row level security;
alter table fleet.bug_report_files   enable row level security;
alter table fleet.bug_report_replies enable row level security;
-- No policies: written by the Edge Function (service role), read through the
-- admin functions below.

-- ------------------------------------------------------------------ admin website
-- The list, without logs or screenshots.
create or replace function public.admin_bug_reports() returns jsonb
language plpgsql stable security definer set search_path = '' as $$
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  return coalesce((
    select jsonb_agg(jsonb_build_object(
        'id', r.id, 'code', r.code, 'kind', r.kind, 'area', r.area, 'title', r.title,
        'appVersion', r.app_version, 'createdAt', r.created_at, 'updatedAt', r.updated_at,
        'status', r.status, 'source', r.source, 'reporter', r.reporter, 'isTest', r.is_test,
        'replies', (select count(*) from fleet.bug_report_replies x where x.report_id = r.id),
        'unseenReplies', (select count(*) from fleet.bug_report_replies x
                          where x.report_id = r.id and x.seen_at is null),
        'issueNumber', r.issue_number, 'issueUrl', r.issue_url, 'issueError', r.issue_error,
        'userId', r.user_id, 'email', u.email,
        'name', coalesce(u.raw_user_meta_data ->> 'full_name', u.raw_user_meta_data ->> 'name'),
        'files', (select count(*) from fleet.bug_report_files f where f.report_id = r.id))
      order by r.created_at desc)
    from (select * from fleet.bug_reports order by created_at desc limit 500) r
    left join auth.users u on u.id = r.user_id
  ), '[]'::jsonb);
end;
$$;
revoke all on function public.admin_bug_reports() from public, anon;
grant execute on function public.admin_bug_reports() to authenticated;

-- One report in full: text, context, logs and screenshots (base64).
create or replace function public.admin_bug_report(p_id bigint) returns jsonb
language plpgsql stable security definer set search_path = '' as $$
declare r fleet.bug_reports;
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  select * into r from fleet.bug_reports where id = p_id;
  if r.id is null then
    raise exception 'not_found' using errcode = 'P0002';
  end if;
  return jsonb_build_object(
    'id', r.id, 'code', r.code, 'kind', r.kind, 'area', r.area, 'title', r.title,
    'description', r.description, 'steps', r.steps, 'expected', r.expected, 'actual', r.actual,
    'appVersion', r.app_version, 'context', r.context, 'logs', r.logs,
    'issueNumber', r.issue_number, 'issueUrl', r.issue_url, 'issueError', r.issue_error,
    'createdAt', r.created_at, 'updatedAt', r.updated_at, 'userId', r.user_id,
    'status', r.status, 'source', r.source, 'reporter', r.reporter, 'isTest', r.is_test,
    'replies', coalesce((
      select jsonb_agg(jsonb_build_object('id', x.id, 'body', x.body, 'createdAt', x.created_at,
                                          'seenAt', x.seen_at) order by x.created_at)
      from fleet.bug_report_replies x where x.report_id = r.id), '[]'::jsonb),
    'email', (select email from auth.users where id = r.user_id),
    'files', coalesce((
      select jsonb_agg(jsonb_build_object('name', f.name, 'mime', f.mime,
                                          'data', encode(f.data, 'base64')) order by f.position)
      from fleet.bug_report_files f where f.report_id = r.id), '[]'::jsonb));
end;
$$;
revoke all on function public.admin_bug_report(bigint) from public, anon;
grant execute on function public.admin_bug_report(bigint) to authenticated;

-- Deletes a report (spam, duplicates). The GitHub issue is left as it is.
create or replace function public.admin_delete_bug_report(p_id bigint) returns void
language plpgsql security definer set search_path = '' as $$
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  delete from fleet.bug_reports where id = p_id;
end;
$$;
revoke all on function public.admin_delete_bug_report(bigint) from public, anon;
grant execute on function public.admin_delete_bug_report(bigint) to authenticated;
