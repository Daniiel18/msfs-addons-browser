-- (05/12) Problem reports become a conversation (#23).
--
-- · The pilot can answer the developer from SimFleet: `fleet.bug_report_replies`
--   now records who wrote each message (`author`). For the developer's
--   messages `seen_at` is when the pilot read them; for the pilot's, when the
--   developer read them on the admin website.
-- · When a report is marked done the pilot can say whether he was satisfied
--   (`rating`, with an optional comment). Reopening the report clears it.
-- · `done_at` records when it was marked done (SimFleet announces it).

alter table fleet.bug_report_replies
  add column if not exists author text not null default 'dev' check (author in ('dev', 'pilot'));

alter table fleet.bug_reports add column if not exists done_at timestamptz;
alter table fleet.bug_reports
  add column if not exists rating text check (rating in ('satisfied', 'unsatisfied'));
alter table fleet.bug_reports add column if not exists rating_comment text;
alter table fleet.bug_reports add column if not exists rated_at timestamptz;

update fleet.bug_reports set done_at = updated_at where status = 'done' and done_at is null;

-- ------------------------------------------------------------------ admin website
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
        -- The developer's answers the pilot has not read yet.
        'unseenReplies', (select count(*) from fleet.bug_report_replies x
                          where x.report_id = r.id and x.author = 'dev' and x.seen_at is null),
        -- The pilot's messages the developer has not read yet.
        'pilotUnread', (select count(*) from fleet.bug_report_replies x
                        where x.report_id = r.id and x.author = 'pilot' and x.seen_at is null),
        'doneAt', r.done_at, 'rating', r.rating, 'ratingComment', r.rating_comment, 'ratedAt', r.rated_at,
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
    'doneAt', r.done_at, 'rating', r.rating, 'ratingComment', r.rating_comment, 'ratedAt', r.rated_at,
    'replies', coalesce((
      select jsonb_agg(jsonb_build_object('id', x.id, 'body', x.body, 'author', x.author,
                                          'createdAt', x.created_at, 'seenAt', x.seen_at)
                       order by x.created_at)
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

-- The developer opened a report: the pilot's messages in it are read.
create or replace function public.admin_bug_report_seen(p_id bigint) returns void
language plpgsql security definer set search_path = '' as $$
begin
  if not fleet.is_admin() then
    raise exception 'not_admin' using errcode = '42501';
  end if;
  update fleet.bug_report_replies set seen_at = now()
   where report_id = p_id and author = 'pilot' and seen_at is null;
end;
$$;
revoke all on function public.admin_bug_report_seen(bigint) from public, anon;
grant execute on function public.admin_bug_report_seen(bigint) to authenticated;
