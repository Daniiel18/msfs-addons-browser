/**
 * (v6 #3) Default Live VS credentials (Supabase Realtime).
 *
 * The `anon public` key is public by design (meant to go in clients;
 * protected by RLS and, since Live VS uses NO table — only Realtime's
 * presence + broadcast — it exposes no data). That is why it is embedded here so that
 * the mode works "out of the box" without the user configuring anything.
 *
 * Settings → Live VS still allows OVERRIDING these credentials (e.g.
 * to point to another project); if the fields are empty, these are used.
 */
export const DEFAULT_VS_SUPABASE_URL = "https://irdsvqxnomatntkwfmax.supabase.co";

export const DEFAULT_VS_SUPABASE_KEY =
  "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJzdXBhYmFzZSIsInJlZiI6ImlyZHN2cXhub21hdG50a3dmbWF4Iiwicm9sZSI6ImFub24iLCJpYXQiOjE3ODE5MzY5NTIsImV4cCI6MjA5NzUxMjk1Mn0.WnRtvnrvxoY4v5mDFZWnNeq9iPrmcEK2rRoQN6tW8Nw";

/**
 * Normalizes a Supabase Project URL: strips the REST endpoint suffix
 * (`/rest/v1`) and trailing slashes, leaving the base that supabase-js expects.
 * Robust against the user pasting the URL from the "Data API" panel.
 */
export function normalizeSupabaseUrl(raw: string): string {
  return raw
    .trim()
    .replace(/\/rest\/v1\/?$/i, "")
    .replace(/\/+$/, "");
}
