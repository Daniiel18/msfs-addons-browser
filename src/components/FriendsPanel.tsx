import { useEffect, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import {
  Check,
  Copy,
  Crosshair,
  Flag,
  Gauge,
  Inbox,
  Loader2,
  Mountain,
  Plane,
  PlaneLanding,
  RefreshCw,
  Send,
  Timer,
  UserMinus,
  UserPlus,
  Users,
  X,
} from "lucide-react";
import { t, intlLocale } from "../lib/i18n";
import { cn } from "../lib/cn";
import { isTauri } from "../lib/tauri";
import { gcNm } from "../lib/geo";
import { useUnits } from "../lib/units";
import { useEscapeLayer } from "../lib/escapeLayers";
import { subscribeAvatar, loadAvatar } from "../lib/avatarStore";
import { useAppStore } from "../stores/useAppStore";
import { useDownloadsStore } from "../stores/useDownloadsStore";
import { useConfirmStore } from "../stores/useConfirmStore";
import { acceptedFriends, useCrewStore } from "../stores/useCrewStore";
import {
  useCrewActivityPolling,
  useCrewActivityStore,
  useFlyingFriends,
  type FlyingFriend,
} from "../stores/useCrewActivityStore";
import { useCrewLiveStore } from "../stores/useCrewLiveStore";
import type { AirportBrief, CrewActivity, CrewFriend } from "../lib/types";
import { phaseDisplay } from "./FlyingNowBadge";
import { cleanAircraftLabel, useAircraftPhoto } from "./FlightBookView";
import { Avatar } from "./PilotBadge";

/**
 * (04/12) Friends button in the header (next to the notifications bell) and
 * its side panel: who is flying right now and how it goes, everyone else's
 * latest flight, and adding or accepting friends.
 */
export function FriendsButton() {
  const open = useCrewActivityStore((s) => s.panelOpen);
  const setOpen = useCrewActivityStore((s) => s.setPanelOpen);
  const crew = useCrewStore((s) => s.crew);
  const incoming = crew?.friends.filter((f) => f.status === "incoming").length ?? 0;
  const hasFriends = acceptedFriends(crew).length > 0;
  // Light polling for the «flying» dot; the panel polls faster while open.
  useCrewActivityPolling(120_000, isTauri && hasFriends && !open);
  const flying = useFlyingFriends();

  // Only one side panel at a time (Downloads and the bell close this one).
  const downloadsOpen = useDownloadsStore((s) => s.isPanelOpen);
  useEffect(() => {
    if (downloadsOpen) setOpen(false);
  }, [downloadsOpen, setOpen]);
  useEffect(() => {
    if (open) useDownloadsStore.getState().setPanelOpen(false);
  }, [open]);

  const tooltip =
    incoming > 0
      ? t("friends.button.requests", { n: incoming })
      : flying.length > 0
        ? t("friends.button.flying", { n: flying.length })
        : t("friends.button");

  return (
    <div className="relative">
      <button
        onClick={() => setOpen(!open)}
        aria-label={t("friends.button")}
        title={tooltip}
        className={cn(
          "relative inline-flex h-8 w-8 items-center justify-center rounded-lg border bg-sf-surface text-sf-text/90 transition-colors hover:border-brand-500/40 hover:text-sf-text",
          open ? "border-brand-500/50 text-sf-text" : "border-sf-border",
        )}
      >
        <Users className="h-4 w-4" />
        {incoming > 0 ? (
          <span className="absolute -right-1 -top-1 inline-flex h-4 min-w-[1rem] items-center justify-center rounded-full bg-amber-500 px-1 text-[11px] font-bold text-amber-950 ring-2 ring-slate-950">
            {incoming}
          </span>
        ) : flying.length > 0 ? (
          <span className="absolute -right-0.5 -top-0.5 h-2.5 w-2.5 animate-pulse rounded-full bg-emerald-400 ring-2 ring-slate-950" />
        ) : null}
      </button>
      {createPortal(<FriendsPanel open={open} onClose={() => setOpen(false)} />, document.body)}
    </div>
  );
}

function FriendsPanel({ open, onClose }: { open: boolean; onClose: () => void }) {
  useEscapeLayer(onClose, open);
  return (
    <>
      <AnimatePresence>
        {open && (
          <motion.div
            key="scrim"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.15 }}
            onClick={onClose}
            className="fixed inset-x-0 bottom-0 top-11 z-[46] bg-slate-950/70"
          />
        )}
      </AnimatePresence>
      <AnimatePresence>
        {open && (
          <motion.aside
            key="panel"
            role="dialog"
            aria-modal="true"
            aria-label={t("friends.title")}
            initial={{ x: "100%" }}
            animate={{ x: 0 }}
            exit={{ x: "100%" }}
            transition={{ type: "spring", stiffness: 320, damping: 34 }}
            data-sf-overlay
            className="fixed bottom-0 right-0 top-11 z-[47] flex w-full max-w-md flex-col border-l border-sf-border bg-sf-bg shadow-2xl"
          >
            <PanelBody onClose={onClose} />
          </motion.aside>
        )}
      </AnimatePresence>
    </>
  );
}

type Tab = "activity" | "requests";

function PanelBody({ onClose }: { onClose: () => void }) {
  const crew = useCrewStore((s) => s.crew);
  const crewError = useCrewStore((s) => s.error);
  const activity = useCrewActivityStore((s) => s.activity);
  const loading = useCrewActivityStore((s) => s.loading);
  const error = useCrewActivityStore((s) => s.error);
  const mates = useCrewLiveStore((s) => s.mates);
  const flying = useFlyingFriends();
  useCrewActivityPolling(20_000, isTauri);
  useEffect(() => {
    void useCrewStore.getState().load();
    if (!isTauri) void useCrewActivityStore.getState().load(true);
  }, []);

  const friends = acceptedFriends(crew);
  const incoming = crew?.friends.filter((f) => f.status === "incoming") ?? [];
  const outgoing = crew?.friends.filter((f) => f.status === "outgoing") ?? [];
  const [tab, setTab] = useState<Tab>(() => (incoming.length > 0 ? "requests" : "activity"));
  const [adding, setAdding] = useState(false);

  const flyingIds = new Set(flying.map((f) => f.identity));
  const others: CrewActivity[] = (
    activity ??
    friends.map((f) => ({ identity: f.identity, name: f.name, seenAt: null, online: false, live: null, lastFlight: null }))
  )
    .filter((a) => !flyingIds.has(a.identity))
    .map((a) => ({ ...a, online: a.online || !!mates[a.identity]?.online }))
    // Online first, then whoever flew most recently.
    .sort(
      (a, b) =>
        Number(b.online) - Number(a.online) ||
        (Date.parse(b.lastFlight?.endedAt ?? "") || 0) - (Date.parse(a.lastFlight?.endedAt ?? "") || 0),
    );

  const wantAirports = useCrewActivityStore((s) => s.wantAirports);
  useEffect(() => {
    wantAirports([
      ...flying.flatMap((f) => [f.origin, f.dest]),
      ...others.flatMap((a) => [a.lastFlight?.originIcao, a.lastFlight?.destinationIcao]),
    ]);
  });

  return (
    <>
      <header className="border-b border-sf-border px-5 pb-3 pt-4">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Users className="h-4 w-4 text-brand-300" />
            <h2 className="text-sm font-semibold text-sf-text">{t("friends.title")}</h2>
            {flying.length > 0 && (
              <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-semibold text-emerald-300 ring-1 ring-emerald-500/30">
                <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-emerald-400" />
                {t("friends.flying_count", { n: flying.length })}
              </span>
            )}
          </div>
          <div className="flex items-center gap-1">
            <IconButton
              label={t("friends.refresh")}
              onClick={() => {
                void useCrewStore.getState().load();
                void useCrewActivityStore.getState().load(true);
              }}
            >
              <RefreshCw className={cn("h-4 w-4", loading && "animate-spin")} />
            </IconButton>
            <IconButton label={t("common.close")} onClick={onClose}>
              <X className="h-4 w-4" />
            </IconButton>
          </div>
        </div>

        <MyCode code={crew?.code ?? null} adding={adding} onAdd={() => setAdding((v) => !v)} />
        {adding && <AddFriend onDone={() => setAdding(false)} />}
        {crewError && crewError !== "no_session" && (
          <p className="mt-2 text-[11px] text-amber-300">
            {t(`crew.err.${crewError}`) === `crew.err.${crewError}` ? t("crew.err.other") : t(`crew.err.${crewError}`)}
          </p>
        )}

        <div role="tablist" className="mt-3 grid grid-cols-2 gap-1 rounded-lg bg-sf-surface p-1 ring-1 ring-sf-border">
          <TabButton active={tab === "activity"} onClick={() => setTab("activity")}>
            {t("friends.tab.activity")}
            {friends.length > 0 && <span className="text-sf-muted">{friends.length}</span>}
          </TabButton>
          <TabButton active={tab === "requests"} onClick={() => setTab("requests")}>
            {t("friends.tab.requests")}
            {incoming.length > 0 && (
              <span className="rounded-full bg-amber-500 px-1.5 text-[10px] font-bold text-amber-950">{incoming.length}</span>
            )}
          </TabButton>
        </div>
      </header>

      <div className="flex-1 space-y-5 overflow-y-auto px-4 py-4">
        {tab === "activity" ? (
          <>
            {error && error !== "no_session" && (
              <p className="rounded-lg bg-amber-500/10 px-3 py-2 text-[11px] text-amber-200 ring-1 ring-amber-500/25">
                {t("friends.error")}
              </p>
            )}
            {flying.length > 0 && (
              <Section title={t("friends.flying_now")}>
                {flying.map((f) => (
                  <LiveCard key={f.identity} f={f} onWatch={onClose} />
                ))}
              </Section>
            )}
            {others.length > 0 && (
              <Section title={t("friends.section")}>
                {others.map((a) => (
                  <FriendCard key={a.identity} a={a} />
                ))}
              </Section>
            )}
            {crew != null && friends.length === 0 && (
              <Empty
                icon={<Users className="h-5 w-5" />}
                title={t("friends.empty")}
                hint={t("friends.empty.hint")}
                action={
                  !adding && (
                    <button
                      type="button"
                      onClick={() => setAdding(true)}
                      className="mt-4 inline-flex items-center gap-1.5 rounded-lg bg-brand-500 px-3 py-1.5 text-xs font-semibold text-slate-950 hover:bg-brand-400"
                    >
                      <UserPlus className="h-3.5 w-3.5" />
                      {t("friends.add")}
                    </button>
                  )
                }
              />
            )}
          </>
        ) : (
          <>
            {incoming.length > 0 && (
              <Section title={t("crew.incoming")}>
                {incoming.map((f) => (
                  <RequestRow key={f.identity} friend={f}>
                    <button
                      type="button"
                      onClick={() => void useCrewStore.getState().respond(f.identity, true)}
                      className="inline-flex items-center gap-1 rounded-lg bg-emerald-500 px-2.5 py-1.5 text-[11px] font-semibold text-emerald-950 hover:bg-emerald-400"
                    >
                      <Check className="h-3.5 w-3.5" />
                      {t("crew.accept")}
                    </button>
                    <IconButton label={t("crew.decline")} onClick={() => void useCrewStore.getState().respond(f.identity, false)}>
                      <X className="h-4 w-4" />
                    </IconButton>
                  </RequestRow>
                ))}
              </Section>
            )}
            {outgoing.length > 0 && (
              <Section title={t("crew.outgoing")}>
                {outgoing.map((f) => (
                  <RequestRow key={f.identity} friend={f} pending>
                    <IconButton label={t("crew.withdraw")} onClick={() => void useCrewStore.getState().remove(f.identity)}>
                      <X className="h-4 w-4" />
                    </IconButton>
                  </RequestRow>
                ))}
              </Section>
            )}
            {incoming.length === 0 && outgoing.length === 0 && (
              <Empty icon={<Inbox className="h-5 w-5" />} title={t("friends.requests.empty")} hint={t("friends.requests.empty.hint")} />
            )}
          </>
        )}
      </div>
    </>
  );
}

// ---------------------------------------------------------------------------
// Header parts
// ---------------------------------------------------------------------------

const pretty = (code: string) => (code.length === 8 ? `${code.slice(0, 4)}-${code.slice(4)}` : code);

function MyCode({ code, adding, onAdd }: { code: string | null; adding: boolean; onAdd: () => void }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="mt-3 flex items-stretch gap-2">
      <button
        type="button"
        disabled={!code}
        onClick={async () => {
          if (!code) return;
          try {
            await navigator.clipboard.writeText(pretty(code));
            setCopied(true);
            setTimeout(() => setCopied(false), 1500);
          } catch {
            /* ignore */
          }
        }}
        title={t("crew.copy")}
        className="group flex min-w-0 flex-1 items-center gap-2.5 rounded-lg border border-dashed border-brand-500/40 bg-brand-500/5 px-3 py-2 text-left hover:border-brand-500/70 hover:bg-brand-500/10 disabled:opacity-60"
      >
        <span className="min-w-0 flex-1">
          <span className="block text-[10px] font-medium uppercase tracking-wide text-sf-muted">{t("crew.my_code")}</span>
          <span className="block font-mono text-base font-semibold tracking-[0.2em] text-brand-200">
            {code ? pretty(code) : "····-····"}
          </span>
        </span>
        {copied ? (
          <span className="inline-flex items-center gap-1 text-[11px] font-medium text-emerald-300">
            <Check className="h-3.5 w-3.5" />
            {t("friends.copied")}
          </span>
        ) : (
          <Copy className="h-4 w-4 shrink-0 text-sf-muted group-hover:text-brand-200" />
        )}
      </button>
      <button
        type="button"
        onClick={onAdd}
        aria-expanded={adding}
        className={cn(
          "inline-flex shrink-0 flex-col items-center justify-center gap-0.5 rounded-lg px-3 text-[11px] font-semibold",
          adding ? "bg-sf-raised text-sf-text ring-1 ring-sf-border" : "bg-brand-500 text-slate-950 hover:bg-brand-400",
        )}
      >
        <UserPlus className="h-4 w-4" />
        {t("friends.add")}
      </button>
    </div>
  );
}

function AddFriend({ onDone }: { onDone: () => void }) {
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [sent, setSent] = useState(false);
  const submit = async () => {
    if (!code.trim()) return;
    setBusy(true);
    setSent(false);
    const ok = await useCrewStore.getState().add(code);
    setBusy(false);
    if (ok) {
      setCode("");
      setSent(true);
      setTimeout(onDone, 1800);
    }
  };
  return (
    <form
      className="mt-2"
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <div className="flex items-center gap-2">
        <label htmlFor="friends-add-code" className="sr-only">
          {t("crew.add.label")}
        </label>
        <input
          id="friends-add-code"
          autoFocus
          value={code}
          onChange={(e) => {
            setCode(e.target.value.toUpperCase());
            setSent(false);
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              onDone();
            }
          }}
          maxLength={12}
          placeholder={t("crew.add.placeholder")}
          className="min-w-0 flex-1 rounded-lg border border-sf-border bg-sf-surface px-3 py-2 font-mono text-xs tracking-wider text-sf-text outline-none focus:border-brand-500"
        />
        <button
          type="submit"
          disabled={busy || !code.trim()}
          className="inline-flex items-center gap-1.5 rounded-lg bg-brand-500 px-3 py-2 text-xs font-semibold text-slate-950 hover:bg-brand-400 disabled:opacity-50"
        >
          {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Send className="h-3.5 w-3.5" />}
          {t("friends.send")}
        </button>
      </div>
      {sent && <p className="mt-1.5 text-[11px] text-emerald-300">{t("crew.add.sent")}</p>}
    </form>
  );
}

function TabButton({ active, onClick, children }: { active: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      role="tab"
      aria-selected={active}
      onClick={onClick}
      className={cn(
        "inline-flex items-center justify-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium transition-colors",
        active ? "bg-sf-raised text-sf-text shadow" : "text-sf-muted hover:text-sf-text",
      )}
    >
      {children}
    </button>
  );
}

function IconButton({ label, onClick, children }: { label: string; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      title={label}
      className="rounded-lg p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
    >
      {children}
    </button>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section>
      <h3 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-sf-muted">{title}</h3>
      <ul className="space-y-2.5">{children}</ul>
    </section>
  );
}

function Empty({ icon, title, hint, action }: { icon: ReactNode; title: string; hint: string; action?: ReactNode }) {
  return (
    <div className="flex flex-col items-center px-4 pt-10 text-center">
      <div className="flex h-12 w-12 items-center justify-center rounded-2xl bg-sf-surface text-sf-muted ring-1 ring-sf-border">
        {icon}
      </div>
      <p className="mt-3 text-sm font-medium text-sf-text">{title}</p>
      <p className="mt-1 max-w-[300px] text-xs leading-relaxed text-sf-muted">{hint}</p>
      {action}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Cards
// ---------------------------------------------------------------------------

/** The friend's photo (shared between friends), else his initial. */
function FriendAvatar({ identity, name, size }: { identity: string; name: string | null; size: number }) {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    void loadAvatar(identity).then((u) => alive && setUrl(u));
    const un = subscribeAvatar(identity, (u) => alive && setUrl(u));
    return () => {
      alive = false;
      un();
    };
  }, [identity]);
  return <Avatar avatar={url} name={name} size={size} />;
}

const captain = (name: string | null) => (name ? t("pilot.captain", { name }) : t("pilot.guest"));

const city = (a: AirportBrief | undefined) => a?.municipality || a?.name || "";

/** Big ICAO codes joined by a line; the aircraft sits at `progress` (0–1). */
function RouteLine({
  origin,
  dest,
  progress,
  live,
}: {
  origin: string | null;
  dest: string | null;
  progress: number | null;
  live?: boolean;
}) {
  const airports = useCrewActivityStore((s) => s.airports);
  const o = origin ? airports[origin.toUpperCase()] : undefined;
  const d = dest ? airports[dest.toUpperCase()] : undefined;
  const pct = progress == null ? null : Math.round(progress * 100);
  return (
    <div>
      <div className="flex items-center gap-3">
        <span className="font-mono text-xl font-bold tracking-tight text-sf-text">{origin ?? "····"}</span>
        <div className="relative h-5 flex-1">
          <div className="absolute inset-x-0 top-1/2 border-t border-dashed border-slate-500/60" />
          {pct != null && (
            <div
              className={cn("absolute left-0 top-1/2 h-0.5 -translate-y-1/2 rounded-full", live ? "bg-emerald-400" : "bg-brand-400")}
              style={{ width: `${pct}%` }}
            />
          )}
          <Plane
            className={cn(
              "absolute top-1/2 h-4 w-4 -translate-x-1/2 -translate-y-1/2 rotate-45",
              live ? "text-emerald-300" : "text-brand-300",
            )}
            style={{ left: `${pct ?? 50}%` }}
          />
        </div>
        <span className="font-mono text-xl font-bold tracking-tight text-sf-text">{dest ?? "····"}</span>
      </div>
      {(o || d) && (
        <div className="mt-0.5 flex justify-between gap-3 text-[11px] text-sf-muted">
          <span className="truncate">{city(o)}</span>
          <span className="truncate text-right">{city(d)}</span>
        </div>
      )}
    </div>
  );
}

function LiveCard({ f, onWatch }: { f: FlyingFriend; onWatch: () => void }) {
  const u = useUnits();
  const airports = useCrewActivityStore((s) => s.airports);
  const photo = useAircraftPhoto(f.registration);
  const phase = f.phase ? phaseDisplay(f.phase) : null;
  const d = f.dest ? airports[f.dest.toUpperCase()] : undefined;
  const o = f.origin ? airports[f.origin.toUpperCase()] : undefined;
  const total =
    o?.latitude != null && o.longitude != null && d?.latitude != null && d.longitude != null
      ? gcNm([o.longitude, o.latitude], [d.longitude, d.latitude])
      : null;
  const left = d?.latitude != null && d.longitude != null ? gcNm([f.lon, f.lat], [d.longitude, d.latitude]) : null;
  const progress = total && left != null && total > 1 ? Math.max(0, Math.min(1, 1 - left / total)) : null;
  const etaMs = left != null && f.gsKt != null && f.gsKt > 60 ? Date.now() + (left / f.gsKt) * 3600_000 : null;
  const elapsed = f.startedAt ? (Date.now() - Date.parse(f.startedAt)) / 1000 : null;
  const aircraft = cleanAircraftLabel(f.aircraft ?? "") || f.aircraft;

  return (
    <li className="overflow-hidden rounded-2xl border border-emerald-500/30 bg-sf-surface shadow-lg shadow-emerald-950/20">
      <div className="relative h-28">
        {photo ? (
          <img src={photo} alt="" referrerPolicy="no-referrer" className="absolute inset-0 h-full w-full object-cover" />
        ) : (
          <div className="absolute inset-0 bg-gradient-to-br from-emerald-900/50 via-sf-raised to-sf-surface" />
        )}
        <div className="absolute inset-0 bg-gradient-to-t from-sf-surface via-sf-surface/60 to-transparent" />
        <span className="absolute left-3 top-3 inline-flex items-center gap-1.5 rounded-full bg-slate-950/70 px-2 py-0.5 text-[10px] font-bold uppercase tracking-wide text-rose-300 ring-1 ring-rose-500/40 backdrop-blur">
          <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-rose-400" />
          {t("friends.live")}
        </span>
        {phase && (
          <span className={cn("absolute right-3 top-3 rounded-full border px-2 py-0.5 text-[10px] font-semibold backdrop-blur", phase.toneClass)}>
            {phase.short}
          </span>
        )}
        <div className="absolute inset-x-3 bottom-2 flex items-end gap-2.5">
          <FriendAvatar identity={f.identity} name={f.name} size={40} />
          <div className="min-w-0 pb-0.5">
            <div className="truncate text-sm font-semibold text-sf-text">{captain(f.name)}</div>
            <div className="truncate text-[11px] text-sf-text/70">
              {[f.callsign, aircraft, f.registration].filter(Boolean).join(" · ")}
            </div>
          </div>
        </div>
      </div>

      <div className="space-y-3 px-3 pb-3 pt-2">
        <RouteLine origin={f.origin} dest={f.dest} progress={progress} live />
        <div className="grid grid-cols-4 gap-1.5">
          <Metric icon={<Mountain className="h-3 w-3" />} label={t("friends.alt")} value={u.fmt.altitude(f.altFt)} />
          <Metric icon={<Gauge className="h-3 w-3" />} label={t("friends.speed")} value={u.fmt.speed(f.gsKt)} />
          <Metric icon={<Timer className="h-3 w-3" />} label={t("friends.elapsed")} value={elapsed != null && elapsed > 0 ? duration(elapsed) : "—"} />
          <Metric icon={<Flag className="h-3 w-3" />} label={t("friends.eta")} value={etaMs != null ? clock(etaMs) : "—"} />
        </div>
        {left != null && progress != null && (
          <p className="text-center text-[11px] text-sf-muted">
            {t("friends.progress", { pct: Math.round(progress * 100) })} · {t("friends.left", { dist: u.fmt.distance(left) })}
          </p>
        )}
        <button
          type="button"
          onClick={() => {
            useCrewActivityStore.getState().requestFocus(f.identity);
            useAppStore.getState().setView("inflight");
            onWatch();
          }}
          className="inline-flex w-full items-center justify-center gap-1.5 rounded-lg bg-emerald-500 px-3 py-2 text-xs font-semibold text-emerald-950 hover:bg-emerald-400"
        >
          <Crosshair className="h-3.5 w-3.5" />
          {t("friends.watch")}
        </button>
      </div>
    </li>
  );
}

function Metric({ icon, label, value }: { icon: ReactNode; label: string; value: string }) {
  return (
    <div className="rounded-lg bg-sf-bg/70 px-2 py-1.5 ring-1 ring-sf-border">
      <div className="flex items-center gap-1 text-[9px] font-medium uppercase tracking-wide text-sf-muted">
        {icon}
        <span className="truncate">{label}</span>
      </div>
      <div className="mt-0.5 truncate font-mono text-xs font-semibold text-sf-text">{value}</div>
    </div>
  );
}

const GRADE_TONE: Record<string, string> = {
  A: "bg-emerald-500/15 text-emerald-300 ring-emerald-500/40",
  B: "bg-sky-500/15 text-sky-300 ring-sky-500/40",
  C: "bg-amber-500/15 text-amber-300 ring-amber-500/40",
  D: "bg-orange-500/15 text-orange-300 ring-orange-500/40",
  F: "bg-rose-500/15 text-rose-300 ring-rose-500/40",
};

/** Landing rate colour: soft, firm, hard. */
const landingTone = (fpm: number) => {
  const v = Math.abs(fpm);
  return v <= 250 ? "text-emerald-300" : v <= 450 ? "text-sky-300" : v <= 650 ? "text-amber-300" : "text-rose-300";
};

function FriendCard({ a }: { a: CrewActivity }) {
  const f = a.lastFlight;
  const photo = useAircraftPhoto(f?.registration ?? null);
  const u = useUnits();
  const aircraft = f ? cleanAircraftLabel(f.aircraft ?? "") || f.aircraft : null;
  const when = f?.endedAt ?? f?.startedAt ?? null;
  const grade = f?.scoreGrade?.charAt(0).toUpperCase() ?? null;

  return (
    <li className="group overflow-hidden rounded-2xl border border-sf-border bg-sf-surface transition-colors hover:border-slate-500/50">
      <div className="flex items-center gap-3 px-3 pt-3">
        <span className="relative shrink-0">
          <FriendAvatar identity={a.identity} name={a.name} size={40} />
          <span
            className={cn(
              "absolute -bottom-0.5 -right-0.5 h-3 w-3 rounded-full ring-2 ring-sf-surface",
              a.online ? "bg-emerald-400" : "bg-slate-500",
            )}
          />
        </span>
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-semibold text-sf-text">{captain(a.name)}</div>
          <div className={cn("text-[11px]", a.online ? "text-emerald-300" : "text-sf-muted")}>
            {a.online ? t("friends.online") : a.seenAt ? t("friends.seen", { ago: ago(a.seenAt) }) : t("friends.offline")}
          </div>
        </div>
        <RemoveFriend identity={a.identity} name={a.name} />
      </div>

      {f ? (
        <div className="m-3 mt-2.5 overflow-hidden rounded-xl bg-sf-bg/70 ring-1 ring-sf-border">
          <div className="flex items-center justify-between gap-2 border-b border-dashed border-sf-border px-3 py-1.5 text-[10px] font-medium uppercase tracking-wide text-sf-muted">
            <span className="inline-flex items-center gap-1">
              <PlaneLanding className="h-3 w-3" />
              {t("friends.last_flight")}
            </span>
            {when && <span className="normal-case tracking-normal">{date(when)}</span>}
          </div>
          <div className="flex gap-3 px-3 py-2.5">
            <div className="min-w-0 flex-1">
              <RouteLine origin={f.originIcao} dest={f.destinationIcao} progress={null} />
              {(aircraft || f.registration) && (
                <div className="mt-1.5 truncate text-[11px] text-sf-muted">
                  {[aircraft, f.registration, f.airline].filter(Boolean).join(" · ")}
                </div>
              )}
            </div>
            {grade && (
              <div
                className={cn(
                  "flex w-12 shrink-0 flex-col items-center justify-center rounded-lg ring-1",
                  GRADE_TONE[grade] ?? "bg-sf-raised text-sf-text ring-sf-border",
                )}
                title={t("friends.grade", { grade })}
              >
                <span className="text-xl font-bold leading-none">{grade}</span>
                <span className="mt-0.5 text-[9px] font-medium uppercase tracking-wide opacity-80">{t("friends.grade_short")}</span>
              </div>
            )}
          </div>
          <div className="flex items-stretch border-t border-sf-border">
            {photo && <img src={photo} alt="" referrerPolicy="no-referrer" className="w-20 shrink-0 object-cover" />}
            <div className="grid flex-1 grid-cols-3 divide-x divide-sf-border">
              <Fact label={t("friends.duration")} value={f.flightTimeS != null ? duration(f.flightTimeS) : "—"} />
              <Fact label={t("friends.distance")} value={f.distanceNm != null ? u.fmt.distance(f.distanceNm) : "—"} />
              <Fact
                label={t("friends.landing")}
                value={f.landingFpm != null ? u.fmt.vs(f.landingFpm) : "—"}
                tone={f.landingFpm != null ? landingTone(f.landingFpm) : undefined}
              />
            </div>
          </div>
        </div>
      ) : (
        <p className="m-3 mt-2.5 rounded-xl bg-sf-bg/70 px-3 py-3 text-center text-[11px] text-sf-muted ring-1 ring-sf-border">
          {t("friends.no_flights")}
        </p>
      )}
    </li>
  );
}

function Fact({ label, value, tone }: { label: string; value: string; tone?: string }) {
  return (
    <div className="px-2.5 py-2 text-center">
      <div className="text-[9px] font-medium uppercase tracking-wide text-sf-muted">{label}</div>
      <div className={cn("mt-0.5 truncate font-mono text-xs font-semibold text-sf-text", tone)}>{value}</div>
    </div>
  );
}

function RemoveFriend({ identity, name }: { identity: string; name: string | null }) {
  return (
    <button
      type="button"
      onClick={async () => {
        const choice = await useConfirmStore.getState().ask({
          title: t("crew.remove.confirm_title"),
          lines: [t("crew.remove.confirm_body", { name: name ?? "" })],
          confirmLabel: t("crew.remove"),
          tone: "danger",
        });
        if (choice === "confirm") await useCrewStore.getState().remove(identity);
      }}
      aria-label={t("crew.remove")}
      title={t("crew.remove")}
      className="rounded-lg p-1.5 text-sf-muted opacity-0 transition-opacity hover:bg-sf-raised hover:text-rose-300 focus:opacity-100 group-hover:opacity-100"
    >
      <UserMinus className="h-4 w-4" />
    </button>
  );
}

function RequestRow({ friend, pending, children }: { friend: CrewFriend; pending?: boolean; children: ReactNode }) {
  return (
    <li className="flex items-center gap-3 rounded-xl border border-sf-border bg-sf-surface px-3 py-2.5">
      <FriendAvatar identity={friend.identity} name={friend.name} size={36} />
      <div className="min-w-0 flex-1">
        <div className="truncate text-sm font-medium text-sf-text">{captain(friend.name)}</div>
        <div className="text-[11px] text-sf-muted">
          {pending
            ? friend.since
              ? t("friends.request.sent", { ago: ago(friend.since) })
              : t("crew.outgoing")
            : t("friends.request.wants")}
        </div>
      </div>
      <div className="flex shrink-0 items-center gap-1">{children}</div>
    </li>
  );
}

// ---------------------------------------------------------------------------
// Formatting
// ---------------------------------------------------------------------------

function duration(seconds: number): string {
  const m = Math.max(0, Math.round(seconds / 60));
  const h = Math.floor(m / 60);
  return h > 0 ? `${h} h ${String(m % 60).padStart(2, "0")} min` : `${m} min`;
}

function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString(intlLocale(), { hour: "2-digit", minute: "2-digit" });
}

function date(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  return d.toLocaleDateString(intlLocale(), { day: "numeric", month: "short", year: "numeric" });
}

function ago(iso: string): string {
  const ms = Date.now() - Date.parse(iso);
  if (!Number.isFinite(ms)) return "";
  const rtf = new Intl.RelativeTimeFormat(intlLocale(), { numeric: "auto" });
  const min = Math.round(ms / 60_000);
  if (min < 60) return rtf.format(-Math.max(1, min), "minute");
  const h = Math.round(min / 60);
  if (h < 48) return rtf.format(-h, "hour");
  return rtf.format(-Math.round(h / 24), "day");
}
