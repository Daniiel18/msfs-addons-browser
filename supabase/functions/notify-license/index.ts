// SimFleet licence e-mail. Sends the user a themed message when the owner
// changes their licence. Called by the admin website after admin_set_license.
//
// POST /functions/v1/notify-license   Authorization: Bearer <admin access token>
// body: { userId: "<uuid>" }
//
// The caller must be an admin (their e-mail is in fleet.admins). The function
// reads the user's profile (e-mail, name, language) and current licence and
// sends the e-mail with Resend. The Resend key is a Supabase secret, never in
// the app or the repository.

import { createClient } from "npm:@supabase/supabase-js@2.49.4";
import postgres from "npm:postgres@3.4.5";

// The `licensing` schema is not exposed to the REST API, so read it over SQL.
const sql = postgres(Deno.env.get("SUPABASE_DB_URL")!, { max: 2, prepare: false });

const RESEND_KEY = Deno.env.get("RESEND_API_KEY")!;
const FROM = Deno.env.get("RESEND_FROM") ?? "SimFleet <onboarding@resend.dev>";
const OPEN_URL = "simfleet://open";

const cors = {
  "access-control-allow-origin": "*",
  "access-control-allow-headers": "authorization, content-type, apikey",
  "access-control-allow-methods": "POST, OPTIONS",
};
const reply = (status: number, body: Record<string, unknown>) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json", ...cors } });

type Lang = "es" | "en";
type Kind = "activated" | "suspended" | "revoked" | "updated";

interface Ctx {
  name: string;
  status: string;
  expiresAt: string | null;
  maxDevices: number;
}

function kindOf(status: string): Kind {
  if (status === "active") return "activated";
  if (status === "suspended") return "suspended";
  if (status === "revoked") return "revoked";
  return "suspended"; // pending
}

function fmtDate(iso: string | null, lang: Lang): string {
  if (!iso) return lang === "es" ? "Para siempre" : "Forever";
  return new Date(iso).toLocaleDateString(lang === "es" ? "es-ES" : "en-US", { day: "2-digit", month: "short", year: "numeric" });
}

// Copy per language and kind.
const COPY: Record<Lang, Record<Kind, { chip: string; title: string; body: (c: Ctx) => string; cta: string; ctaReq: boolean }>> = {
  es: {
    activated: { chip: "LICENCIA ACTIVADA", title: "Tu licencia ya está activa", cta: "Abrir SimFleet", ctaReq: false,
      body: (c) => `Hola ${c.name}, tu acceso a SimFleet ha sido activado. Ya puedes abrir la app e iniciar sesión con tu cuenta de Google.` },
    suspended: { chip: "ACCESO SUSPENDIDO", title: "Tu acceso a SimFleet se ha pausado", cta: "Solicitar licencia nuevamente", ctaReq: true,
      body: (c) => `Hola ${c.name}, tu licencia ha pasado a suspendida. SimFleet se bloqueará y pedirá iniciar sesión de nuevo. Si crees que es un error, abre SimFleet y solicita la licencia otra vez.` },
    revoked: { chip: "ACCESO RETIRADO", title: "Tu acceso a SimFleet ha terminado", cta: "Solicitar licencia nuevamente", ctaReq: true,
      body: (c) => `Hola ${c.name}, tu licencia ha sido retirada y SimFleet quedará bloqueado. Si necesitas acceso, abre SimFleet y solicita la licencia.` },
    updated: { chip: "LICENCIA ACTUALIZADA", title: "Tu licencia se actualizó", cta: "Abrir SimFleet", ctaReq: false,
      body: (c) => `Hola ${c.name}, tu licencia de SimFleet se ha actualizado.` },
  },
  en: {
    activated: { chip: "LICENCE ACTIVATED", title: "Your licence is now active", cta: "Open SimFleet", ctaReq: false,
      body: (c) => `Hi ${c.name}, your access to SimFleet has been activated. You can open the app and sign in with your Google account.` },
    suspended: { chip: "ACCESS SUSPENDED", title: "Your SimFleet access is paused", cta: "Request a licence again", ctaReq: true,
      body: (c) => `Hi ${c.name}, your licence is now suspended. SimFleet will lock and ask you to sign in again. If this is a mistake, open SimFleet and request a licence again.` },
    revoked: { chip: "ACCESS REMOVED", title: "Your SimFleet access has ended", cta: "Request a licence again", ctaReq: true,
      body: (c) => `Hi ${c.name}, your licence has been removed and SimFleet will lock. If you need access, open SimFleet and request a licence.` },
    updated: { chip: "LICENCE UPDATED", title: "Your licence was updated", cta: "Open SimFleet", ctaReq: false,
      body: (c) => `Hi ${c.name}, your SimFleet licence was updated.` },
  },
};

function html(lang: Lang, kind: Kind, c: Ctx): string {
  const t = COPY[lang][kind];
  const accent = kind === "activated" || kind === "updated" ? "#35cdb2,#22a893" : kind === "revoked" ? "#f43f5e,#e11d48" : "#f5a524,#e0701a";
  const chipBg = kind === "activated" || kind === "updated" ? "rgba(53,205,178,.15);color:#6fe0cb" : kind === "revoked" ? "rgba(244,63,94,.15);color:#fda4af" : "rgba(245,165,36,.15);color:#f5c87a";
  const showDetails = kind === "activated" || kind === "updated";
  const foreverLabel = lang === "es" ? "Vigencia" : "Valid until";
  const pcsLabel = lang === "es" ? "PCs permitidos" : "Allowed PCs";
  const statusLabel = lang === "es" ? "Estado" : "Status";
  const activeWord = lang === "es" ? "Activa" : "Active";
  const footer = lang === "es" ? "Recibes este correo porque tienes una cuenta de SimFleet." : "You get this e-mail because you have a SimFleet account.";
  const details = showDetails ? `
    <tr><td style="padding:20px 32px 0;">
      <table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="background:#2c2c2e;border-radius:12px;">
        <tr><td style="padding:14px 18px;border-bottom:1px solid rgba(255,255,255,.07);font-size:14px;"><span style="color:#a1a1a6;">${statusLabel}</span><span style="float:right;color:#6fe0cb;font-weight:600;">${activeWord}</span></td></tr>
        <tr><td style="padding:14px 18px;border-bottom:1px solid rgba(255,255,255,.07);font-size:14px;"><span style="color:#a1a1a6;">${foreverLabel}</span><span style="float:right;color:#ededf0;">${fmtDate(c.expiresAt, lang)}</span></td></tr>
        <tr><td style="padding:14px 18px;font-size:14px;"><span style="color:#a1a1a6;">${pcsLabel}</span><span style="float:right;color:#ededf0;">${c.maxDevices}</span></td></tr>
      </table></td></tr>` : "";
  return `<!doctype html><html lang="${lang}"><body style="margin:0;background:#141416;font-family:'Segoe UI',system-ui,-apple-system,sans-serif;padding:24px 12px;">
  <table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="max-width:600px;margin:0 auto;background:#1c1c1e;border:1px solid rgba(255,255,255,.1);border-radius:16px;overflow:hidden;">
    <tr><td style="height:4px;background:linear-gradient(90deg,${accent});"></td></tr>
    <tr><td style="padding:28px 32px 8px;">
      <table role="presentation" cellpadding="0" cellspacing="0"><tr>
        <td style="width:40px;height:40px;background:#22a893;border-radius:11px;text-align:center;vertical-align:middle;font-size:20px;">&#9992;&#65039;</td>
        <td style="padding-left:12px;font-size:17px;font-weight:600;color:#ededf0;">SimFleet</td>
      </tr></table></td></tr>
    <tr><td style="padding:14px 32px 0;">
      <span style="display:inline-block;background:${chipBg};font-size:12px;font-weight:600;padding:5px 12px;border-radius:999px;">${t.chip}</span>
      <h1 style="margin:16px 0 6px;font-size:22px;color:#ededf0;">${t.title}</h1>
      <p style="margin:0;color:#a1a1a6;font-size:15px;line-height:1.55;">${t.body(c)}</p>
    </td></tr>
    ${details}
    <tr><td style="padding:24px 32px 6px;" align="center">
      <a href="${OPEN_URL}" style="display:inline-block;background:#22a893;color:#ffffff;text-decoration:none;font-weight:600;font-size:15px;padding:13px 30px;border-radius:10px;">${t.cta}</a>
    </td></tr>
    <tr><td style="padding:18px 32px 28px;">
      <p style="margin:0;color:#6b6b70;font-size:12px;line-height:1.6;text-align:center;">${footer}<br>SimFleet</p>
    </td></tr>
  </table></body></html>`;
}

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return new Response("ok", { headers: cors });
  if (req.method !== "POST") return reply(405, { error: "method" });
  try {
    // The caller must be an admin.
    const authHeader = req.headers.get("Authorization") ?? "";
    const caller = createClient(Deno.env.get("SUPABASE_URL")!, Deno.env.get("SUPABASE_ANON_KEY")!, {
      global: { headers: { Authorization: authHeader } },
      auth: { persistSession: false },
    });
    const { data: isAdmin, error: adminErr } = await caller.rpc("admin_is_admin");
    if (adminErr || !isAdmin) return reply(403, { error: "not_admin" });

    const { userId } = await req.json();
    if (!userId) return reply(400, { error: "no_user" });

    const rows = await sql`
      select p.email, p.display_name, p.locale, l.status, l.expires_at, l.max_devices
      from licensing.profiles p join licensing.licenses l on l.user_id = p.user_id
      where p.user_id = ${userId} limit 1`;
    const row = rows[0];
    if (!row?.email) return reply(404, { error: "no_user" });

    const lang: Lang = (row.locale ?? "es").startsWith("en") ? "en" : "es";
    const kind = kindOf(row.status);
    const ctx: Ctx = { name: (row.display_name ?? "").split(" ")[0] || (lang === "es" ? "piloto" : "pilot"), status: row.status, expiresAt: row.expires_at, maxDevices: row.max_devices };
    const subjects: Record<Kind, string> = {
      activated: lang === "es" ? "Tu licencia de SimFleet está activa" : "Your SimFleet licence is active",
      suspended: lang === "es" ? "Tu acceso a SimFleet se ha pausado" : "Your SimFleet access is paused",
      revoked: lang === "es" ? "Tu acceso a SimFleet ha terminado" : "Your SimFleet access has ended",
      updated: lang === "es" ? "Tu licencia de SimFleet se actualizó" : "Your SimFleet licence was updated",
    };

    const res = await fetch("https://api.resend.com/emails", {
      method: "POST",
      headers: { Authorization: `Bearer ${RESEND_KEY}`, "content-type": "application/json" },
      body: JSON.stringify({ from: FROM, to: row.email, subject: subjects[kind], html: html(lang, kind, ctx) }),
    });
    if (!res.ok) return reply(502, { error: "resend", detail: await res.text() });
    return reply(200, { ok: true, sent: row.email, kind, lang });
  } catch (e) {
    return reply(500, { error: String(e) });
  }
});
