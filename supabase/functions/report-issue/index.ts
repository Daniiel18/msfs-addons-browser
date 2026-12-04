// SimFleet in-app problem reports (#23).
//
// POST /functions/v1/report-issue   Authorization: Bearer <user access token>
//
// body (from SimFleet, action "submit" or omitted):
//   { kind: "bug" | "feature" | "feedback", area, title, description,
//     steps?, expected?, actual?, appVersion, publicContext: {…},
//     context: {…}, logs?: string,
//     files?: [{ name, mime, data /* base64 */ }] }
//   → { code, issueUrl | null }
//
// body (from the admin website): { action: "retry" }
//   → opens the GitHub issues still missing; answers only fleet.admins.
//
// The report (logs, context, screenshots) is stored privately in
// fleet.bug_reports. The public GitHub issue carries only what the pilot wrote
// plus version, sim, Windows and screen — never logs, names or e-mails. The
// GitHub token is the GITHUB_TOKEN secret (fine-grained, Issues read/write on
// the public repository only). Without it the report is kept and the issue is
// opened later with "retry".

import postgres from "npm:postgres@3.4.5";
import { createClient } from "npm:@supabase/supabase-js@2.49.4";

const REPO = Deno.env.get("GITHUB_REPO") ?? "Daniiel18/SimFleet";
const PER_DAY = 10; // reports per pilot per 24 h
const MAX_FILES = 4;
const MAX_FILE_BYTES = 2_000_000;
const MAX_LOGS = 600_000;
const MAX_CONTEXT = 200_000;
const MIMES = ["image/png", "image/jpeg", "image/webp"];

const sql = postgres(Deno.env.get("SUPABASE_DB_URL")!, { max: 2, prepare: false });
const admin = createClient(
  Deno.env.get("SUPABASE_URL")!,
  Deno.env.get("SUPABASE_SERVICE_ROLE_KEY")!,
  { auth: { persistSession: false } },
);

function reply(status: number, body: Record<string, unknown>) {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "content-type": "application/json",
      "access-control-allow-origin": "*",
      "access-control-allow-headers": "authorization, content-type, apikey, x-client-info",
    },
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
  files: number;
};

const KIND_LABEL: Record<string, string> = { bug: "bug", feature: "enhancement", feedback: "question" };

/** Markdown quote-safe block: the pilot's text as written, in a section. */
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
    ["Screenshots", r.files > 0 ? `${r.files} (private)` : "none"],
  ];
  out += "### Details\n\n| | |\n|---|---|\n";
  for (const [k, v] of rows) if (v) out += `| ${k} | ${String(v).replace(/\|/g, "/").replace(/\n/g, " ")} |\n`;
  out += "\n_Sent from SimFleet. Logs, context and screenshots are attached privately to report "
    + `\`${r.code}\` for the developer._\n`;
  return out;
}

/** Opens the GitHub issue of a stored report; records the outcome. */
async function openIssue(id: number): Promise<string | null> {
  const [r] = await sql<Row[]>`
    select b.id, b.code, b.kind, b.area, b.title, b.description, b.steps, b.expected, b.actual,
           b.app_version, b.context,
           (select count(*)::int from fleet.bug_report_files f where f.report_id = b.id) as files
    from fleet.bug_reports b where b.id = ${id} and b.issue_number is null`;
  if (!r) return null;
  const token = Deno.env.get("GITHUB_TOKEN");
  if (!token) {
    await sql`update fleet.bug_reports set issue_error = 'no_token' where id = ${id}`;
    return null;
  }
  const prefix = r.kind === "bug" ? "[Bug]" : r.kind === "feature" ? "[Feature]" : "[Feedback]";
  const res = await fetch(`https://api.github.com/repos/${REPO}/issues`, {
    method: "POST",
    headers: {
      authorization: `Bearer ${token}`,
      accept: "application/vnd.github+json",
      "x-github-api-version": "2022-11-28",
      "user-agent": "simfleet-report-issue",
    },
    body: JSON.stringify({
      title: `${prefix} ${r.title}`.slice(0, 200),
      body: issueBody(r),
      labels: [KIND_LABEL[r.kind] ?? "bug"],
    }),
  });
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

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return reply(204, {});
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

  // ---------------------------------------------------------------- admin: retry
  if (body.action === "retry") {
    const email = (user.email ?? "").toLowerCase();
    const [isAdmin] = await sql`select 1 from fleet.admins where lower(email) = ${email}`;
    if (!email || !isAdmin) return reply(403, { code: "not_admin" });
    const pending = await sql<{ id: number }[]>`
      select id from fleet.bug_reports where issue_number is null order by created_at limit 20`;
    let opened = 0;
    for (const p of pending) if (await openIssue(p.id)) opened++;
    return reply(200, { pending: pending.length, opened });
  }

  // ---------------------------------------------------------------- SimFleet: submit
  const [license] = await sql`select status, expires_at from licensing.licenses where user_id = ${user.id}`;
  const expired = license?.expires_at && new Date(license.expires_at).getTime() <= Date.now();
  if (!license || license.status !== "active" || expired) return reply(403, { code: "license_required" });

  const [{ n }] = await sql`select count(*)::int as n from fleet.bug_reports
                            where user_id = ${user.id} and created_at > now() - interval '24 hours'`;
  if (n >= PER_DAY) return reply(429, { code: "too_many" });

  const kind = text(body.kind, 16);
  if (!["bug", "feature", "feedback"].includes(kind)) return reply(400, { code: "bad_kind" });
  const title = text(body.title, 140);
  const description = text(body.description, 8000);
  if (!title || !description) return reply(400, { code: "missing_text" });

  const context = {
    public: typeof body.publicContext === "object" && body.publicContext ? body.publicContext : {},
    private: typeof body.context === "object" && body.context ? body.context : {},
  };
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

  let id = 0;
  let code = "";
  for (let attempt = 0; attempt < 3 && !id; attempt++) {
    code = newCode();
    try {
      const [row] = await sql`
        insert into fleet.bug_reports (code, user_id, kind, area, title, description, steps, expected,
                                       actual, app_version, context, logs)
        values (${code}, ${user.id}, ${kind}, ${text(body.area, 64) || null}, ${title}, ${description},
                ${text(body.steps, 4000) || null}, ${text(body.expected, 2000) || null},
                ${text(body.actual, 2000) || null}, ${text(body.appVersion, 32) || null},
                ${sql.json(context)}, ${logs})
        returning id`;
      id = row.id;
    } catch (e) {
      if (!String(e).includes("bug_reports_code_key")) throw e;
    }
  }
  if (!id) return reply(500, { code: "no_code" });
  let position = 0;
  for (const f of files) {
    await sql`insert into fleet.bug_report_files (report_id, position, name, mime, data)
              values (${id}, ${position++}, ${f.name}, ${f.mime}, ${f.data})`;
  }

  let issueUrl: string | null = null;
  try {
    issueUrl = await openIssue(id);
  } catch (e) {
    await sql`update fleet.bug_reports set issue_error = ${String(e).slice(0, 300)} where id = ${id}`;
  }
  return reply(200, { code, issueUrl });
});
