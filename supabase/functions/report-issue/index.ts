// SimFleet in-app problem reports (#23).
//
// POST /functions/v1/report-issue   Authorization: Bearer <user access token>
//
// From SimFleet (the pilot's licence session):
//   { action: "submit", kind: "bug" | "feature" | "feedback", area, title,
//     description, steps?, expected?, actual?, appVersion, publicContext: {…},
//     context: {…}, logs?: string, files?: [{ name, mime, data /* base64 */ }],
//     test?: boolean }                         → { code, issueUrl | null }
//   { action: "mine" }                         → { reports: [...] } (own, with answers)
//                                                  (first picks up issues closed/reopened on GitHub)
//   { action: "seen", replyIds: number[] }     → { ok }
//   { action: "message", id, body, public? }   → the pilot answers in his report (public: also
//                                                  posted on the issue with the code, no name)
//   { action: "rate", id, satisfied, comment? } → done reports: was he satisfied?
//                                                  (not satisfied reopens it as in_progress)
//
// From the admin website (fleet.admins only):
//   { action: "sync" }                         → picks up GitHub changes (closed, reopened, deleted)
//   { action: "delete", id }                   → deletes the report and its issue (or closes it
//                                                  as "not planned" if the token can't delete)
//   { action: "retry" }                        → opens the GitHub issues still missing
//   { action: "reply", id, body }              → answer the pilot (and comment on GitHub)
//   { action: "status", id, status }           → open | in_progress | done (closes/reopens the issue)
//   { action: "create", kind, area?, title, description, steps?, expected?,
//     actual?, reporter?, appVersion?, publish? } → a report logged by hand
//
// The report (logs, context, screenshots) is stored privately in
// fleet.bug_reports. The public GitHub issue carries only what the pilot wrote
// plus version, sim, Windows and screen — never logs, names or e-mails. Reports
// from SimFleet's test environment (`test: true`) are kept but never published.
// The GitHub token is the GITHUB_TOKEN secret (fine-grained, Issues read/write
// on the public repository only). Without it the report is kept and the issue
// is opened later with "retry".

import postgres from "npm:postgres@3.4.5";
import { createClient } from "npm:@supabase/supabase-js@2.49.4";

const REPO = Deno.env.get("GITHUB_REPO") ?? "Daniiel18/SimFleet";
const PER_DAY = 10; // reports per pilot per 24 h
const MAX_FILES = 4;
const MAX_FILE_BYTES = 2_000_000;
const MAX_LOGS = 600_000;
const MAX_CONTEXT = 200_000;
const MIMES = ["image/png", "image/jpeg", "image/webp"];
const KINDS = ["bug", "feature", "feedback"];
const STATUSES = ["open", "in_progress", "done"];
const MESSAGES_PER_DAY = 30; // pilot messages per pilot per 24 h

const sql = postgres(Deno.env.get("SUPABASE_DB_URL")!, { max: 2, prepare: false });
const admin = createClient(
  Deno.env.get("SUPABASE_URL")!,
  Deno.env.get("SUPABASE_SERVICE_ROLE_KEY")!,
  { auth: { persistSession: false } },
);

const CORS = {
  "access-control-allow-origin": "*",
  "access-control-allow-headers": "authorization, content-type, apikey, x-client-info",
  "access-control-allow-methods": "POST, OPTIONS",
};

function reply(status: number, body: Record<string, unknown>) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json", ...CORS },
  });
}

const text = (v: unknown, max: number) =>
  typeof v === "string" ? v.replace(/\u0000/g, "").trim().slice(0, max) : "";

function newCode(): string {
  const alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
  const bytes = crypto.getRandomValues(new Uint8Array(6));
  return "SF-" + Array.from(bytes, (b) => alphabet[b % alphabet.length]).join("");
}

type Row = {
  id: number;
  code: string;
  kind: string;
  area: string | null;
  title: string;
  description: string;
  steps: string | null;
  expected: string | null;
  actual: string | null;
  app_version: string | null;
  context: Record<string, unknown>;
  source: string;
  files: number;
};

const KIND_LABEL: Record<string, string> = { bug: "bug", feature: "enhancement", feedback: "question" };

/** Markdown section with the pilot's text as written. */
function section(title: string, body: string | null | undefined): string {
  const t = (body ?? "").trim();
  return t ? `### ${title}\n\n${t}\n\n` : "";
}

function issueBody(r: Row): string {
  const pub = (r.context?.public ?? {}) as Record<string, string | null>;
  let out = "";
  out += section(r.kind === "bug" ? "What happened?" : r.kind === "feature" ? "Proposed solution" : "Feedback", r.description);
  if (r.kind === "bug") {
    out += section("Steps to reproduce", r.steps);
    out += section("Expected behavior", r.expected);
    out += section("Actual behavior", r.actual);
  }
  const rows: [string, string | null | undefined][] = [
    ["Report", r.code],
    ["Area", r.area],
    ["SimFleet version", r.app_version],
    ["Build", pub.build],
    ["Simulator", pub.sim],
    ["Windows version", pub.windows],
    ["Screenshots", r.files > 0 ? `${r.files} (private)` : r.source === "manual" ? null : "none"],
  ];
  out += "### Details\n\n| | |\n|---|---|\n";
  for (const [k, v] of rows) if (v) out += `| ${k} | ${String(v).replace(/\|/g, "/").replace(/\n/g, " ")} |\n`;
  out += r.source === "manual"
    ? `\n_Logged by the developer as report \`${r.code}\`._\n`
    : "\n_Sent from SimFleet. Logs, context and screenshots are attached privately to report "
      + `\`${r.code}\` for the developer._\n`;
  return out;
}

async function github(path: string, method: string, body: unknown): Promise<Response | null> {
  const token = Deno.env.get("GITHUB_TOKEN");
  if (!token) return null;
  return await fetch(`https://api.github.com/repos/${REPO}${path}`, {
    method,
    headers: {
      authorization: `Bearer ${token}`,
      accept: "application/vnd.github+json",
      "x-github-api-version": "2022-11-28",
      "user-agent": "simfleet-report-issue",
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
}

/** Opens the GitHub issue of a stored report; records the outcome. */
async function openIssue(id: number): Promise<string | null> {
  const [r] = await sql<Row[]>`
    select b.id, b.code, b.kind, b.area, b.title, b.description, b.steps, b.expected, b.actual,
           b.app_version, b.context, b.source,
           (select count(*)::int from fleet.bug_report_files f where f.report_id = b.id) as files
    from fleet.bug_reports b
    where b.id = ${id} and b.issue_number is null and not b.is_test`;
  if (!r) return null;
  const prefix = r.kind === "bug" ? "[Bug]" : r.kind === "feature" ? "[Feature]" : "[Feedback]";
  const res = await github("/issues", "POST", {
    title: `${prefix} ${r.title}`.slice(0, 200),
    body: issueBody(r),
    labels: [KIND_LABEL[r.kind] ?? "bug"],
  });
  if (!res) {
    await sql`update fleet.bug_reports set issue_error = 'no_token' where id = ${id}`;
    return null;
  }
  if (!res.ok) {
    const detail = `${res.status} ${(await res.text()).slice(0, 300)}`;
    await sql`update fleet.bug_reports set issue_error = ${detail} where id = ${id}`;
    return null;
  }
  const issue = await res.json();
  await sql`update fleet.bug_reports
            set issue_number = ${issue.number}, issue_url = ${issue.html_url}, issue_error = null
            where id = ${id}`;
  return issue.html_url as string;
}

/** Last GitHub pull per pilot ("*" = the admin's pull of every report),
 *  per instance, so listing stays cheap. */
const LAST_PULL = new Map<string, number>();
const PULL_EVERY_MS = 60_000;

/**
 * GitHub -> SimFleet: an issue closed on GitHub (by hand or by a "Fixes #N"
 * commit) marks the report done; one reopened there puts a done report back
 * in progress; one deleted there (410 Gone) deletes the report; the
 * developer's own comments there become answers the pilot sees. With a user
 * only that pilot's linked reports are checked, without one (admin website)
 * the most recent linked reports of everybody; at most once a minute.
 */
async function pullIssueStates(userId: string | null): Promise<void> {
  const key = userId ?? "*";
  const now = Date.now();
  if (now - (LAST_PULL.get(key) ?? 0) < PULL_EVERY_MS) return;
  LAST_PULL.set(key, now);
  const linked = await sql<{ id: number; status: string; issue_number: number }[]>`
    select id::int as id, status, issue_number from fleet.bug_reports
    where issue_number is not null and not is_test
      and (${userId}::uuid is null or user_id = ${userId}::uuid)
    order by created_at desc limit ${userId ? 20 : 60}`;
  await Promise.all(linked.map(async (r) => {
    const res = await github(`/issues/${r.issue_number}`, "GET", undefined);
    if (res?.status === 410) {
      await sql`delete from fleet.bug_reports where id = ${r.id} and issue_number = ${r.issue_number}`;
      return;
    }
    if (!res?.ok) return;
    const issue = await res.json();
    await pullComments(r.id, r.issue_number).catch(() => {});
    if (issue.state === "closed" && issue.state_reason !== "not_planned" && r.status !== "done") {
      await sql`update fleet.bug_reports
                set status = 'done', done_at = coalesce(done_at, now()), updated_at = now()
                where id = ${r.id}`;
    } else if (issue.state === "open" && r.status === "done") {
      await sql`update fleet.bug_reports
                set status = 'in_progress', done_at = null, rating = null, rating_comment = null,
                    rated_at = null, updated_at = now()
                where id = ${r.id}`;
    }
  }));
}

const OWNER = REPO.split("/")[0].toLowerCase();
const PILOT_MARK = "**Pilot**";

/** Public comment for a pilot's message: the report code, never the name. */
function pilotComment(code: string, body: string): string {
  return `${PILOT_MARK} (\`${code}\`, via SimFleet):\n\n${body}`;
}

/** Posts a message as an issue comment and links it to the reply. */
async function postComment(replyId: number, issueNumber: number, body: string): Promise<boolean> {
  const res = await github(`/issues/${issueNumber}/comments`, "POST", { body });
  if (!res?.ok) return false;
  const c = await res.json();
  await sql`update fleet.bug_report_replies set gh_comment_id = ${c.id} where id = ${replyId}`;
  return true;
}

/**
 * GitHub -> SimFleet: comments the developer (the repository owner) wrote
 * directly on the issue become answers the pilot sees. Comments posted from
 * here are already linked; other people's comments stay on GitHub only.
 */
async function pullComments(reportId: number, issueNumber: number): Promise<void> {
  const res = await github(`/issues/${issueNumber}/comments?per_page=100`, "GET", undefined);
  if (!res?.ok) return;
  const comments = await res.json() as { id: number; body: string; created_at: string; user?: { login?: string } }[];
  for (const c of comments) {
    if ((c.user?.login ?? "").toLowerCase() !== OWNER) continue;
    const body = (c.body ?? "").trim();
    if (!body || body.startsWith(PILOT_MARK)) continue;
    const [known] = await sql`select 1 from fleet.bug_report_replies where gh_comment_id = ${c.id}`;
    if (known) continue;
    // An answer sent from the website whose comment id isn't saved yet.
    const [same] = await sql`
      update fleet.bug_report_replies set gh_comment_id = ${c.id}
      where id = (select id from fleet.bug_report_replies
                  where report_id = ${reportId} and author = 'dev' and gh_comment_id is null
                    and body = ${body} order by created_at desc limit 1)
      returning id`;
    if (same) continue;
    await sql`
      insert into fleet.bug_report_replies (report_id, body, author, created_at, gh_comment_id)
      values (${reportId}, ${body.slice(0, 8000)}, 'dev', ${c.created_at}, ${c.id})
      on conflict (gh_comment_id) do nothing`;
    await sql`update fleet.bug_reports set updated_at = now() where id = ${reportId}`;
  }
}

/**
 * Takes a deleted report's issue off GitHub: deletes it when the token may
 * (repository admin), otherwise closes it as "not planned".
 */
async function removeIssue(number: number): Promise<"deleted" | "closed" | "failed"> {
  const res = await github(`/issues/${number}`, "GET", undefined);
  if (res?.status === 410 || res?.status === 404) return "deleted";
  if (!res?.ok) return "failed";
  const issue = await res.json();
  const token = Deno.env.get("GITHUB_TOKEN")!;
  const del = await fetch("https://api.github.com/graphql", {
    method: "POST",
    headers: { authorization: `Bearer ${token}`, "user-agent": "simfleet-report-issue" },
    body: JSON.stringify({
      query: "mutation($id: ID!) { deleteIssue(input: { issueId: $id }) { clientMutationId } }",
      variables: { id: issue.node_id },
    }),
  }).catch(() => null);
  if (del?.ok && !(await del.json())?.errors) return "deleted";
  if (issue.state === "closed") return "closed";
  const close = await github(`/issues/${number}`, "PATCH", { state: "closed", state_reason: "not_planned" });
  return close?.ok ? "closed" : "failed";
}

function decodeBase64(s: string): Uint8Array | null {
  try {
    const bin = atob(s.replace(/^data:[^,]*,/, ""));
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  } catch {
    return null;
  }
}

/** Inserts a report with a fresh unique code. */
async function insertReport(fields: {
  userId: string | null;
  source: "app" | "manual";
  reporter: string | null;
  isTest: boolean;
  kind: string;
  area: string | null;
  title: string;
  description: string;
  steps: string | null;
  expected: string | null;
  actual: string | null;
  appVersion: string | null;
  context: Record<string, unknown>;
  logs: string | null;
}): Promise<{ id: number; code: string }> {
  for (let attempt = 0; attempt < 3; attempt++) {
    const code = newCode();
    try {
      const [row] = await sql`
        insert into fleet.bug_reports (code, user_id, source, reporter, is_test, kind, area, title,
                                       description, steps, expected, actual, app_version, context, logs)
        values (${code}, ${fields.userId}, ${fields.source}, ${fields.reporter}, ${fields.isTest},
                ${fields.kind}, ${fields.area}, ${fields.title}, ${fields.description}, ${fields.steps},
                ${fields.expected}, ${fields.actual}, ${fields.appVersion}, ${sql.json(fields.context)},
                ${fields.logs})
        returning id`;
      return { id: Number(row.id), code };
    } catch (e) {
      if (!String(e).includes("bug_reports_code_key")) throw e;
    }
  }
  throw new Error("no_code");
}

async function isAdmin(email: string | undefined): Promise<boolean> {
  const e = (email ?? "").toLowerCase();
  if (!e) return false;
  const [row] = await sql`select 1 from fleet.admins where lower(email) = ${e}`;
  return !!row;
}

Deno.serve(async (req) => {
  // A 204 must not carry a body: the browser's preflight would fail.
  if (req.method === "OPTIONS") return new Response(null, { status: 204, headers: CORS });
  if (req.method !== "POST") return reply(405, { code: "method" });

  const token = (req.headers.get("authorization") ?? "").replace(/^Bearer\s+/i, "");
  const { data: auth, error: authError } = await admin.auth.getUser(token);
  if (authError || !auth?.user) return reply(401, { code: "signed_out" });
  const user = auth.user;

  let body: Record<string, unknown>;
  try {
    body = await req.json();
  } catch {
    return reply(400, { code: "bad_request" });
  }
  const action = typeof body.action === "string" ? body.action : "submit";

  // ================================================================ pilot
  if (action === "mine") {
    // Best effort: a GitHub hiccup must not hide the pilot's reports.
    await pullIssueStates(user.id).catch(() => {});
    const reports = await sql`
      select b.id::int as id, b.code, b.kind, b.title, b.status, b.issue_url as "issueUrl",
             b.created_at as "createdAt", b.updated_at as "updatedAt", b.is_test as "isTest",
             b.done_at as "doneAt", b.rating, b.rating_comment as "ratingComment", b.rated_at as "ratedAt",
             coalesce((select jsonb_agg(jsonb_build_object('id', x.id, 'body', x.body, 'author', x.author,
                                                          'createdAt', x.created_at, 'seenAt', x.seen_at)
                                        order by x.created_at)
                       from fleet.bug_report_replies x where x.report_id = b.id), '[]'::jsonb) as replies
      from fleet.bug_reports b
      where b.user_id = ${user.id}
      order by b.created_at desc
      limit 50`;
    return reply(200, { reports });
  }

  if (action === "seen") {
    const ids = (Array.isArray(body.replyIds) ? body.replyIds : [])
      .map((v) => Number(v))
      .filter((v) => Number.isInteger(v))
      .slice(0, 200);
    if (ids.length) {
      await sql`
        update fleet.bug_report_replies x set seen_at = now()
        from fleet.bug_reports b
        where x.report_id = b.id and b.user_id = ${user.id} and x.seen_at is null
          and x.author = 'dev' and x.id = any(${sql.array(ids)}::bigint[])`;
    }
    return reply(200, { ok: true });
  }

  if (action === "message" || action === "rate") {
    const id = Number(body.id);
    if (!Number.isInteger(id)) return reply(400, { code: "bad_request" });
    const [own] = await sql`select status, code, issue_number, is_test from fleet.bug_reports
                            where id = ${id} and user_id = ${user.id}`;
    if (!own) return reply(404, { code: "not_found" });

    if (action === "message") {
      const message = text(body.body, 4000);
      if (!message) return reply(400, { code: "missing_text" });
      const [{ n }] = await sql`
        select count(*)::int as n from fleet.bug_report_replies x
        join fleet.bug_reports b on b.id = x.report_id
        where b.user_id = ${user.id} and x.author = 'pilot' and x.created_at > now() - interval '1 day'`;
      if (n >= MESSAGES_PER_DAY) return reply(429, { code: "too_many" });
      const [row] = await sql`
        insert into fleet.bug_report_replies (report_id, body, author) values (${id}, ${message}, 'pilot')
        returning id::int as id, body, author, created_at as "createdAt", seen_at as "seenAt"`;
      await sql`update fleet.bug_reports set updated_at = now() where id = ${id}`;
      // Posted on the public issue (code only, no name) only from SimFleet
      // versions that tell the pilot so (`public: true`); older ones promise
      // the messages stay private.
      if (body.public === true && own.issue_number && !own.is_test) {
        await postComment(row.id, own.issue_number, pilotComment(own.code, message)).catch(() => false);
      }
      return reply(200, { reply: row });
    }

    // rate
    if (own.status !== "done") return reply(409, { code: "not_done" });
    if (typeof body.satisfied !== "boolean") return reply(400, { code: "bad_request" });
    const comment = text(body.comment, 1000) || null;
    if (body.satisfied) {
      await sql`
        update fleet.bug_reports set rating = 'satisfied', rating_comment = ${comment}, rated_at = now()
        where id = ${id}`;
      return reply(200, { rating: "satisfied", status: "done" });
    }
    // Not satisfied: the report goes back to «in progress», keeping the
    // verdict and its comment so the developer sees why it was reopened.
    const [r] = await sql`
      update fleet.bug_reports set rating = 'unsatisfied', rating_comment = ${comment}, rated_at = now(),
        status = 'in_progress', done_at = null, updated_at = now()
      where id = ${id} returning issue_number, is_test`;
    if (r?.issue_number && !r.is_test) {
      await github(`/issues/${r.issue_number}`, "PATCH", { state: "open" });
    }
    return reply(200, { rating: "unsatisfied", status: "in_progress" });
  }

  // ================================================================ admin
  if (["sync", "delete", "retry", "reply", "status", "create"].includes(action)) {
    if (!(await isAdmin(user.email))) return reply(403, { code: "not_admin" });

    if (action === "sync") {
      await pullIssueStates(null).catch(() => {});
      return reply(200, { ok: true });
    }

    if (action === "retry") {
      const pending = await sql<{ id: number }[]>`
        select id from fleet.bug_reports
        where issue_number is null and not is_test order by created_at limit 20`;
      let opened = 0;
      for (const p of pending) if (await openIssue(p.id)) opened++;
      return reply(200, { pending: pending.length, opened });
    }

    const id = Number(body.id);

    if (action === "delete") {
      if (!Number.isInteger(id)) return reply(400, { code: "bad_request" });
      const [r] = await sql`select issue_number from fleet.bug_reports where id = ${id}`;
      if (!r) return reply(404, { code: "not_found" });
      const onGithub = r.issue_number ? await removeIssue(r.issue_number) : "none";
      await sql`delete from fleet.bug_reports where id = ${id}`;
      return reply(200, { deleted: true, github: onGithub });
    }

    if (action === "reply") {
      const message = text(body.body, 8000);
      if (!Number.isInteger(id) || !message) return reply(400, { code: "bad_request" });
      const [r] = await sql`select issue_number from fleet.bug_reports where id = ${id}`;
      if (!r) return reply(404, { code: "not_found" });
      const [row] = await sql`
        insert into fleet.bug_report_replies (report_id, body) values (${id}, ${message})
        returning id::int as id, body, created_at as "createdAt", seen_at as "seenAt"`;
      await sql`update fleet.bug_reports set updated_at = now() where id = ${id}`;
      let commented = false;
      if (r.issue_number) commented = await postComment(row.id, r.issue_number, message).catch(() => false);
      return reply(200, { reply: row, commented });
    }

    if (action === "status") {
      const status = text(body.status, 16);
      if (!Number.isInteger(id) || !STATUSES.includes(status)) return reply(400, { code: "bad_request" });
      const [r] = await sql`
        update fleet.bug_reports set status = ${status}, updated_at = now(),
          -- Done: SimFleet tells the pilot and asks whether he was satisfied;
          -- a new resolution (it was not done) asks again, so an earlier
          -- verdict is dropped. Reopened by the developer: the verdict no
          -- longer applies. (Right-hand status is the old row value.)
          done_at = case when ${status} <> 'done' then null
                         when status = 'done' then coalesce(done_at, now()) else now() end,
          rating = case when ${status} = 'done' and status = 'done' then rating else null end,
          rating_comment = case when ${status} = 'done' and status = 'done' then rating_comment else null end,
          rated_at = case when ${status} = 'done' and status = 'done' then rated_at else null end
        where id = ${id} returning issue_number`;
      if (!r) return reply(404, { code: "not_found" });
      let synced = false;
      if (r.issue_number) {
        const res = await github(`/issues/${r.issue_number}`, "PATCH", {
          state: status === "done" ? "closed" : "open",
          ...(status === "done" ? { state_reason: "completed" } : {}),
        });
        synced = !!res?.ok;
      }
      return reply(200, { status, synced });
    }

    // create
    const kind = text(body.kind, 16);
    const title = text(body.title, 140);
    const description = text(body.description, 8000);
    if (!KINDS.includes(kind)) return reply(400, { code: "bad_kind" });
    if (!title || !description) return reply(400, { code: "missing_text" });
    const { id: newId, code } = await insertReport({
      userId: null,
      source: "manual",
      reporter: text(body.reporter, 200) || null,
      isTest: false,
      kind,
      area: text(body.area, 64) || null,
      title,
      description,
      steps: text(body.steps, 4000) || null,
      expected: text(body.expected, 2000) || null,
      actual: text(body.actual, 2000) || null,
      appVersion: text(body.appVersion, 32) || null,
      context: { public: {}, private: {} },
      logs: null,
    });
    const issueUrl = body.publish === true ? await openIssue(newId) : null;
    return reply(200, { id: newId, code, issueUrl });
  }

  if (action !== "submit") return reply(400, { code: "bad_action" });

  // ================================================================ SimFleet: submit
  const [license] = await sql`select status, expires_at from licensing.licenses where user_id = ${user.id}`;
  const expired = license?.expires_at && new Date(license.expires_at).getTime() <= Date.now();
  if (!license || license.status !== "active" || expired) return reply(403, { code: "license_required" });

  const [{ n }] = await sql`select count(*)::int as n from fleet.bug_reports
                            where user_id = ${user.id} and created_at > now() - interval '24 hours'`;
  if (n >= PER_DAY) return reply(429, { code: "too_many" });

  const kind = text(body.kind, 16);
  if (!KINDS.includes(kind)) return reply(400, { code: "bad_kind" });
  const title = text(body.title, 140);
  const description = text(body.description, 8000);
  if (!title || !description) return reply(400, { code: "missing_text" });

  const context = {
    public: typeof body.publicContext === "object" && body.publicContext ? body.publicContext : {},
    private: typeof body.context === "object" && body.context ? body.context : {},
  } as Record<string, unknown>;
  if (JSON.stringify(context).length > MAX_CONTEXT) return reply(413, { code: "too_large" });
  const logs = text(body.logs, MAX_LOGS) || null;

  const files: { name: string; mime: string; data: Uint8Array }[] = [];
  for (const f of Array.isArray(body.files) ? body.files.slice(0, MAX_FILES) : []) {
    const mime = text(f?.mime, 32);
    const data = typeof f?.data === "string" ? decodeBase64(f.data) : null;
    if (!MIMES.includes(mime) || !data || data.length === 0) continue;
    if (data.length > MAX_FILE_BYTES) return reply(413, { code: "file_too_large" });
    files.push({ name: text(f?.name, 120) || "screenshot", mime, data });
  }

  const isTest = body.test === true;
  let created: { id: number; code: string };
  try {
    created = await insertReport({
      userId: user.id,
      source: "app",
      reporter: null,
      isTest,
      kind,
      area: text(body.area, 64) || null,
      title,
      description,
      steps: text(body.steps, 4000) || null,
      expected: text(body.expected, 2000) || null,
      actual: text(body.actual, 2000) || null,
      appVersion: text(body.appVersion, 32) || null,
      context,
      logs,
    });
  } catch {
    return reply(500, { code: "no_code" });
  }
  let position = 0;
  for (const f of files) {
    await sql`insert into fleet.bug_report_files (report_id, position, name, mime, data)
              values (${created.id}, ${position++}, ${f.name}, ${f.mime}, ${f.data})`;
  }

  let issueUrl: string | null = null;
  if (!isTest) {
    try {
      issueUrl = await openIssue(created.id);
    } catch (e) {
      await sql`update fleet.bug_reports set issue_error = ${String(e).slice(0, 300)} where id = ${created.id}`;
    }
  }
  return reply(200, { code: created.code, issueUrl, test: isTest });
});
