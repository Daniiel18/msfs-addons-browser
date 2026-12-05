import { useEffect, useState } from "react";
import { FileUp, FolderCog, FolderOpen, Loader2, RotateCcw } from "lucide-react";
import type { AutosaveConfig, AutosaveFolders } from "../lib/types";
import { api } from "../lib/tauri";
import { t } from "../lib/i18n";
import { cn } from "../lib/cn";
import { useUnits } from "../lib/units";

const FT_PER_M = 1 / 0.3048;

/**
 * (#22) «Flight autosave»: SimFleet saves the flight in progress through
 * SimConnect every few minutes once airborne above a minimum height, so a
 * sim crash does not lose it. Interval and height are the pilot's choice.
 * Below, the folders (SimFleet's saves, PMDG's panel states) and loading any
 * .FLT in the sim.
 */
export function AutosaveSettings() {
  const [cfg, setCfg] = useState<AutosaveConfig | null>(null);
  const [folders, setFolders] = useState<AutosaveFolders | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const u = useUnits();
  const meters = u.unit.altitude === "m";

  useEffect(() => {
    api.autosaveConfig().then(setCfg).catch(() => {});
    api.autosaveFolders().then(setFolders).catch(() => {});
  }, []);

  if (!cfg) return null;

  // (05/12) Explorer directly, as MSFS_Autosave does (the folder is created
  // when missing).
  const openDir = async (path: string) => {
    setError(null);
    try {
      await api.autosaveOpenDir(path);
    } catch (e) {
      setError(t("autosave.dir.open_failed", { error: String(e) }));
    }
  };
  const setDir = async (path: string | null) => {
    setError(null);
    try {
      setFolders(await api.autosaveSetDir(path));
    } catch (e) {
      setError(t("autosave.dir.set_failed", { error: String(e) }));
    }
  };
  const chooseDir = async () => {
    const picked = await api.pickFolderPath({ title: t("autosave.dir.pick"), defaultPath: folders?.saves });
    if (picked) await setDir(picked);
  };

  const save = async (next: AutosaveConfig) => {
    setCfg(next);
    try {
      setCfg(await api.autosaveSetConfig(next));
    } catch {
      /* keeps what the pilot typed; the next change retries */
    }
  };

  const openFlt = async () => {
    setError(null);
    const path = await api.pickFilePath([{ name: t("autosave.flt_filter"), extensions: ["flt", "FLT"] }]);
    if (!path) return;
    setLoading(true);
    try {
      await api.autosaveLoad(path, null);
    } catch (e) {
      const code = String(e);
      const key = `autosave.load.err.${code}`;
      setError(t(key) === key ? code : t(key));
    } finally {
      setLoading(false);
    }
  };

  const shownHeight = meters ? Math.round(cfg.minAglFt / FT_PER_M) : cfg.minAglFt;

  return (
    <div className="space-y-2">
      <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
        <div className="flex items-center justify-between gap-3">
          <span>
            <span className="block text-xs text-sf-text">{t("autosave.enabled")}</span>
            <span className="mt-0.5 block text-[11px] text-sf-muted">
              {cfg.enabled
                ? t("autosave.summary", { min: cfg.intervalMin, height: `${u.fmt.altitude(cfg.minAglFt)}` })
                : t("autosave.summary.off")}
            </span>
          </span>
          <button
            type="button"
            role="switch"
            aria-checked={cfg.enabled}
            aria-label={t("autosave.enabled")}
            onClick={() => void save({ ...cfg, enabled: !cfg.enabled })}
            className={cn(
              "relative h-6 w-11 shrink-0 rounded-full border p-0 transition-colors",
              cfg.enabled ? "border-brand-400 bg-brand-500" : "border-slate-600 bg-sf-border",
            )}
          >
            <span
              className={cn(
                "absolute left-0 top-0.5 h-5 w-5 rounded-full bg-white shadow-md transition-transform",
                cfg.enabled ? "translate-x-[22px]" : "translate-x-0.5",
              )}
            />
          </button>
        </div>

        <div className={cn("mt-3 grid grid-cols-2 gap-3", !cfg.enabled && "pointer-events-none opacity-50")}>
          <NumberField
            label={t("autosave.interval")}
            suffix={t("autosave.minutes")}
            value={cfg.intervalMin}
            min={1}
            max={120}
            onCommit={(v) => void save({ ...cfg, intervalMin: v })}
          />
          <NumberField
            label={t("autosave.minHeight")}
            suffix={meters ? "m" : "ft"}
            value={shownHeight}
            min={0}
            max={meters ? 12192 : 40000}
            step={meters ? 50 : 100}
            onCommit={(v) => void save({ ...cfg, minAglFt: meters ? Math.round(v * FT_PER_M) : v })}
          />
        </div>
        <p className="mt-3 text-[11px] leading-relaxed text-sf-muted/80">{t("autosave.note")}</p>
      </div>

      {folders && (
        <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
          <div className="flex items-center justify-between gap-3">
            <span className="text-xs text-sf-text">{t("autosave.dir.title")}</span>
            <span className="rounded bg-sf-raised px-1.5 py-px text-[10px] text-sf-muted">
              {folders.custom ? t("autosave.dir.custom") : t("autosave.dir.default")}
            </span>
          </div>
          <p
            className="mt-1.5 truncate rounded bg-sf-bg px-2 py-1 font-mono text-[11px] text-sf-text/90"
            title={folders.saves}
          >
            {folders.saves}
          </p>
          <p className="mt-1.5 text-[11px] leading-relaxed text-sf-muted">{t("autosave.dir.hint")}</p>
          <div className="mt-2 flex flex-wrap gap-2">
            <FolderButton label={t("autosave.folder.saves")} onClick={() => void openDir(folders.saves)} />
            <FolderButton
              label={t("autosave.dir.change")}
              icon={<FolderCog className="h-3.5 w-3.5 text-sf-muted" />}
              onClick={() => void chooseDir()}
            />
            {folders.custom && (
              <FolderButton
                label={t("autosave.dir.reset")}
                icon={<RotateCcw className="h-3.5 w-3.5 text-sf-muted" />}
                onClick={() => void setDir(null)}
              />
            )}
          </div>
        </div>
      )}

      <div className="rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
        <div className="text-xs text-sf-text">{t("autosave.folders")}</div>
        <div className="mt-2 flex flex-wrap gap-2">
          {folders?.pmdg.map((f) => (
            <FolderButton
              key={f.path}
              label={t("autosave.folder.pmdg", { name: f.name.replace(/^pmdg-aircraft-/i, "").toUpperCase() })}
              onClick={() => void openDir(f.path)}
            />
          ))}
        </div>
        {folders && folders.pmdg.length > 0 && (
          <p className="mt-2 text-[11px] text-sf-muted">{t("autosave.folder.pmdg_hint")}</p>
        )}
      </div>

      <div className="flex items-center justify-between gap-3 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
        <span className="min-w-0">
          <span className="block text-xs text-sf-text">{t("autosave.open_flt")}</span>
          <span className="block text-[11px] text-sf-muted">{t("autosave.open_flt_hint")}</span>
          {error && <span className="mt-1 block text-[11px] text-rose-300">{error}</span>}
        </span>
        <button
          type="button"
          onClick={() => void openFlt()}
          disabled={loading}
          className="inline-flex shrink-0 items-center gap-1.5 rounded-md border border-sf-border bg-sf-bg px-3 py-1.5 text-xs text-sf-text hover:border-brand-500/40 disabled:opacity-50"
        >
          {loading ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <FileUp className="h-3.5 w-3.5" />}
          {t("autosave.open_flt")}
        </button>
      </div>
    </div>
  );
}

function FolderButton({ label, onClick, icon }: { label: string; onClick: () => void; icon?: React.ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="inline-flex items-center gap-1.5 rounded-md border border-sf-border bg-sf-bg px-3 py-1.5 text-xs text-sf-text hover:border-brand-500/40"
    >
      {icon ?? <FolderOpen className="h-3.5 w-3.5 text-sf-muted" />}
      {label}
    </button>
  );
}

/** A number box that applies its value on blur or Enter. */
function NumberField({
  label,
  suffix,
  value,
  min,
  max,
  step = 1,
  onCommit,
}: {
  label: string;
  suffix: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  onCommit: (v: number) => void;
}) {
  const [text, setText] = useState(String(value));
  useEffect(() => setText(String(value)), [value]);

  const commit = () => {
    const n = Math.round(Number(text.replace(/,/g, "")));
    if (!Number.isFinite(n)) {
      setText(String(value));
      return;
    }
    const v = Math.min(max, Math.max(min, n));
    setText(String(v));
    if (v !== value) onCommit(v);
  };

  return (
    <label className="block">
      <span className="mb-1 block text-[11px] text-sf-muted">{label}</span>
      <span className="flex items-center gap-1.5">
        <input
          type="number"
          inputMode="numeric"
          value={text}
          min={min}
          max={max}
          step={step}
          onChange={(e) => setText(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") (e.target as HTMLInputElement).blur();
          }}
          className="w-full rounded-md border border-sf-border bg-sf-bg px-2 py-1.5 text-xs tabular-nums text-sf-text focus:border-brand-400 focus:outline-none"
        />
        <span className="text-[11px] text-sf-muted">{suffix}</span>
      </span>
    </label>
  );
}
