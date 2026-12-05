// SimFleet licence service.
//
// POST /functions/v1/license   Authorization: Bearer <user access token>
// body: { action: "activate" | "validate" | "deactivate",
//         device_hash, device_name?, app_version? }
//
// The app signs in with Google through Supabase Auth and sends its access
// token. This function (service role, never shipped in the app) checks the
// licence and the device, records the event, and answers with a lease signed
// with Ed25519. The app only trusts a lease whose signature matches the
// public key built into it, so editing local files cannot grant access.

import postgres from "npm:postgres@3.4.5";
import { createClient } from "npm:@supabase/supabase-js@2.49.4";

const LEASE_DAYS = 7; // how long the app may run without reaching this service
const REAUTH_DAYS = 30; // Google sign-in required again after this

const sql = postgres(Deno.env.get("SUPABASE_DB_URL")!, { max: 2, prepare: false });
const admin = createClient(
  Deno.env.get("SUPABASE_URL")!,
  Deno.env.get("SUPABASE_SERVICE_ROLE_KEY")!,
  { auth: { persistSession: false } },
);

let signingKey: CryptoKey | null = null;
async function key(): Promise<CryptoKey> {
  if (signingKey) return signingKey;
  const pkcs8 = Uint8Array.from(atob(Deno.env.get("LEASE_SIGNING_KEY")!), (c) => c.charCodeAt(0));
  signingKey = await crypto.subtle.importKey("pkcs8", pkcs8, { name: "Ed25519" }, false, ["sign"]);
  return signingKey;
}

const b64url = (bytes: Uint8Array) =>
  btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");

function reply(status: number, body: Record<string, unknown>) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

async function log(
  kind: string,
  ids: { user?: string; license?: string; device?: string },
  detail: string | null,
  appVersion: string | null,
  ip: string | null,
) {
  await sql`insert into licensing.events (user_id, license_id, device_id, kind, detail, app_version, ip)
            values (${ids.user ?? null}, ${ids.license ?? null}, ${ids.device ?? null},
                    ${kind}, ${detail}, ${appVersion}, ${ip})`;
}

Deno.serve(async (req) => {
  if (req.method !== "POST") return reply(405, { code: "method" });
  const ip = (req.headers.get("x-forwarded-for") ?? "").split(",")[0].trim() || null;

  const token = (req.headers.get("authorization") ?? "").replace(/^Bearer\s+/i, "");
  const { data: auth, error: authError } = await admin.auth.getUser(token);
  if (authError || !auth?.user) return reply(401, { code: "signed_out" });
  const user = auth.user;

  let body: { action?: string; device_hash?: string; device_name?: string; app_version?: string };
  try {
    body = await req.json();
  } catch {
    return reply(400, { code: "bad_request" });
  }
  const action = body.action ?? "validate";
  const deviceHash = (body.device_hash ?? "").trim();
  const appVersion = (body.app_version ?? "").slice(0, 32) || null;
  const deviceName = (body.device_name ?? "").slice(0, 80) || null;
  if (!/^[0-9a-f]{64}$/.test(deviceHash)) return reply(400, { code: "bad_device" });
  if (!["activate", "validate", "deactivate"].includes(action)) return reply(400, { code: "bad_action" });

  // Monthly Google sign-in: refreshing the session does not count.
  const lastSignIn = user.last_sign_in_at ? new Date(user.last_sign_in_at) : null;
  const reauthAt = lastSignIn ? new Date(lastSignIn.getTime() + REAUTH_DAYS * 86_400_000) : new Date(0);
  if (reauthAt.getTime() <= Date.now()) return reply(403, { code: "reauth_required" });

  await sql`update licensing.profiles set last_seen_at = now(), email = ${user.email ?? ""}
            where user_id = ${user.id}`;
  const [license] = await sql`select id, status, max_devices, expires_at
                              from licensing.licenses where user_id = ${user.id}`;
  if (!license) return reply(403, { code: "pending" }); // trigger missed: treat as not granted

  const [device] = await sql`select id, status from licensing.devices
                             where license_id = ${license.id} and device_hash = ${deviceHash}`;

  if (action === "deactivate") {
    if (device && device.status === "active") {
      await sql`update licensing.devices set status = 'released', released_at = now() where id = ${device.id}`;
      await log("deactivate", { user: user.id, license: license.id, device: device.id }, "by user", appVersion, ip);
    }
    return reply(200, { code: "released" });
  }

  const expired = license.expires_at && new Date(license.expires_at).getTime() <= Date.now();
  if (license.status !== "active" || expired) {
    const code = expired ? "expired" : license.status; // pending | suspended | revoked
    await log("deny", { user: user.id, license: license.id, device: device?.id }, code, appVersion, ip);
    return reply(403, { code });
  }
  if (device?.status === "blocked") {
    await log("deny", { user: user.id, license: license.id, device: device.id }, "device_blocked", appVersion, ip);
    return reply(403, { code: "device_blocked" });
  }

  let deviceId: string;
  if (device && device.status === "active") {
    deviceId = device.id;
    await sql`update licensing.devices set last_validated_at = now(), app_version = ${appVersion},
              device_name = coalesce(${deviceName}, device_name) where id = ${deviceId}`;
    // (04/12) Routine re-checks are NOT logged as events: they ran every
    // minute and buried the real activity (and bloated the history). The
    // device's last_validated_at above is the heartbeat; a denial or a status
    // change is still logged on its own path. `activate` is logged below.
    if (action === "activate") {
      await log("activate", { user: user.id, license: license.id, device: deviceId }, null, appVersion, ip);
    }
  } else {
    const [{ n }] = await sql`select count(*)::int as n from licensing.devices
                              where license_id = ${license.id} and status = 'active'`;
    if (n >= license.max_devices) {
      await log("deny", { user: user.id, license: license.id }, "device_limit", appVersion, ip);
      return reply(403, { code: "device_limit" });
    }
    if (device) {
      deviceId = device.id;
      await sql`update licensing.devices set status = 'active', released_at = null, last_validated_at = now(),
                app_version = ${appVersion}, device_name = coalesce(${deviceName}, device_name)
                where id = ${deviceId}`;
    } else {
      const [row] = await sql`insert into licensing.devices (license_id, device_hash, device_name, app_version, last_validated_at)
                              values (${license.id}, ${deviceHash}, ${deviceName}, ${appVersion}, now())
                              returning id`;
      deviceId = row.id;
    }
    await log("activate", { user: user.id, license: license.id, device: deviceId }, deviceName, appVersion, ip);
  }

  // The lease ends at the first of: offline allowance, monthly sign-in, licence end.
  const now = Date.now();
  let exp = now + LEASE_DAYS * 86_400_000;
  exp = Math.min(exp, reauthAt.getTime());
  if (license.expires_at) exp = Math.min(exp, new Date(license.expires_at).getTime());
  const nonce = crypto.randomUUID();
  await sql`insert into licensing.lease_nonces (nonce, device_id, expires_at)
            values (${nonce}, ${deviceId}, ${new Date(exp)})`;
  await sql`delete from licensing.lease_nonces where expires_at < now() - interval '1 day'`;

  const lease = {
    v: 1,
    sub: user.id,
    email: user.email,
    lic: license.id,
    dev: deviceHash,
    iat: Math.floor(now / 1000),
    exp: Math.floor(exp / 1000),
    reauth: Math.floor(reauthAt.getTime() / 1000),
    nonce,
  };
  const payload = new TextEncoder().encode(JSON.stringify(lease));
  const sig = new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, await key(), payload));
  return reply(200, { code: "ok", lease: b64url(payload), sig: b64url(sig) });
});
