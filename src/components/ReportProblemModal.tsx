import { useEffect, useRef, useState } from "react";
import { motion } from "framer-motion";
import {
  Bug,
  Check,
  ChevronDown,
  ExternalLink,
  FileText,
  Globe,
  ImagePlus,
  Lightbulb,
  Loader2,
  Lock,
  MessageSquare,
  Send,
  Trash2,
  X,
} from "lucide-react";
import { api } from "../lib/tauri";
import { t } from "../lib/i18n";
import { cn } from "../lib/cn";
import { useEscapeLayer } from "../lib/escapeLayers";
import { draftHasContent, useReportStore, type ReportShot } from "../stores/useReportStore";
import type { ReportCollected, ReportKind, ReportOutcome } from "../lib/types";

/** Screens a report can be about (the sidebar's) plus "other". */
const AREAS = [
  "dashboard",
  "search",
  "addons",
  "map",
  "inflight",
  "flightbook",
  "hangar",
  "economy",
  "settings",
  "other",
] as const;

const MAX_IMAGES = 4;
const MAX_SIDE = 1600;
const MIN_TITLE = 4;
const MIN_DESCRIPTION = 10;

const KINDS: { k: ReportKind; icon: typeof Bug; tone: string }[] = [
  { k: "bug", icon: Bug, tone: "text-rose-300 bg-rose-500/15" },
  { k: "feature", icon: Lightbulb, tone: "text-amber-300 bg-amber-500/15" },
  { k: "feedback", icon: MessageSquare, tone: "text-sky-300 bg-sky-500/15" },
];

/** Shrinks an image to at most MAX_SIDE px and re-encodes it as JPEG. */
async function shrink(dataUrl: string): Promise<string> {
  const img = new Image();
  img.src = dataUrl;
  await img.decode();
  const scale = Math.min(1, MAX_SIDE / Math.max(img.width, img.height));
  const c = document.createElement("canvas");
  c.width = Math.round(img.width * scale);
  c.height = Math.round(img.height * scale);
  c.getContext("2d")!.drawImage(img, 0, 0, c.width, c.height);
  return c.toDataURL("image/jpeg", 0.85);
}

const readFile = (f: File) =>
  new Promise<string>((res, rej) => {
    const r = new FileReader();
    r.onload = () => res(String(r.result));
    r.onerror = () => rej(r.error);
    r.readAsDataURL(f);
  });

const areaLabel = (a: string) => (a === "other" ? t("report.area.other") : t(`nav.${a}`));

/**
 * (#23) «Report a problem»: bug, feature request or feedback, from any screen.
 * What the pilot writes (plus version, sim and Windows) becomes a public
 * GitHub issue; the log, the context and the screenshots go privately to the
 * developer. Everything collected can be reviewed before sending. What is
 * written is kept (in memory) when the dialog closes without sending.
 */
export function ReportProblemModal() {
  const open = useReportStore((s) => s.open);
  if (!open) return null;
  return <ReportDialog />;
}

function ReportDialog() {
  const { snapshot, area: currentArea, close, draft, patch, clearDraft } = useReportStore();
  const { kind, title, description, steps, expected, actual, includeSnapshot, includeLogs, shots } = draft;
  const area =
    draft.area ?? ((AREAS as readonly string[]).includes(currentArea) ? currentArea : "other");
  const [collected, setCollected] = useState<ReportCollected | null>(null);
  const [showDetails, setShowDetails] = useState(false);
  const [sending, setSending] = useState(false);
  const [outcome, setOutcome] = useState<ReportOutcome | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const fileRef = useRef<HTMLInputElement | null>(null);
  const titleRef = useRef<HTMLInputElement | null>(null);
  const hasDraft = draftHasContent(draft);

  useEscapeLayer(() => {
    if (!sending) close();
  });

  useEffect(() => {
    if (!title) titleRef.current?.focus();
    // Only on open.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    let alive = true;
    api
      .bugReportCollect(area)
      .then((c) => alive && setCollected(c))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [area]);

  useEffect(() => {
    if (!confirmDiscard) return;
    const id = window.setTimeout(() => setConfirmDiscard(false), 3500);
    return () => window.clearTimeout(id);
  }, [confirmDiscard]);

  const withSnapshot = includeSnapshot && !!snapshot;
  const imageCount = shots.length + (withSnapshot ? 1 : 0);

  const addImages = async (files: File[]) => {
    const room = MAX_IMAGES - imageCount;
    const picked = files.filter((f) => f.type.startsWith("image/")).slice(0, Math.max(room, 0));
    const added: ReportShot[] = [];
    for (const f of picked) {
      try {
        added.push({
          id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
          name: f.name || "image",
          url: await shrink(await readFile(f)),
        });
      } catch {
        /* unreadable image: skipped */
      }
    }
    if (added.length) patch({ shots: [...useReportStore.getState().draft.shots, ...added] });
  };

  // Ctrl+V pastes a screenshot from the clipboard.
  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      const files = [...(e.clipboardData?.files ?? [])].filter((f) => f.type.startsWith("image/"));
      if (files.length) {
        e.preventDefault();
        void addImages(files);
      }
    };
    window.addEventListener("paste", onPaste);
    return () => window.removeEventListener("paste", onPaste);
  });

  const missing =
    title.trim().length < MIN_TITLE
      ? t("report.need.title", { n: MIN_TITLE })
      : description.trim().length < MIN_DESCRIPTION
        ? t("report.need.description", { n: MIN_DESCRIPTION })
        : null;
  const canSend = !missing && !sending;

  const send = async () => {
    if (!canSend) return;
    setSending(true);
    setError(null);
    try {
      const images: { name: string; url: string }[] = [];
      if (withSnapshot) images.push({ name: "simfleet.jpg", url: await shrink(snapshot!) });
      images.push(...shots.map((s) => ({ name: s.name, url: s.url })));
      const result = await api.bugReportSend({
        kind,
        area,
        title: title.trim(),
        description: description.trim(),
        steps: kind === "bug" ? steps.trim() || null : null,
        expected: kind === "bug" ? expected.trim() || null : null,
        actual: kind === "bug" ? actual.trim() || null : null,
        includeLogs,
        files: images.map((i) => ({
          name: i.name.replace(/\.[a-z0-9]+$/i, "") + ".jpg",
          mime: "image/jpeg",
          data: i.url.replace(/^data:[^,]*,/, ""),
        })),
      });
      // Sent or queued for a later retry: either way it is no longer a draft.
      clearDraft();
      setOutcome(result);
    } catch (e) {
      const code = String(e);
      const key = `report.error.${code}`;
      const msg = t(key);
      setError(msg === key ? t("report.error.other", { code }) : msg);
    } finally {
      setSending(false);
    }
  };

  const discard = () => {
    if (!confirmDiscard) {
      setConfirmDiscard(true);
      return;
    }
    clearDraft();
    setConfirmDiscard(false);
    setError(null);
    titleRef.current?.focus();
  };

  const field =
    "w-full rounded-lg border border-sf-border bg-sf-surface px-3 py-2 text-sm text-sf-text placeholder:text-sf-muted/50 transition focus:border-brand-400 focus:outline-none focus:ring-2 focus:ring-brand-400/20";

  return (
    <motion.div
      role="dialog"
      aria-modal="true"
      aria-labelledby="report-title"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      className="fixed inset-0 z-[80] flex items-center justify-center bg-slate-950/80 p-4 backdrop-blur-sm"
    >
      <motion.div
        initial={{ opacity: 0, y: 10, scale: 0.98 }}
        animate={{ opacity: 1, y: 0, scale: 1 }}
        className={cn(
          "flex max-h-[94vh] w-full flex-col overflow-hidden rounded-2xl border border-sf-border bg-sf-bg shadow-2xl",
          outcome ? "max-w-md" : "max-w-4xl",
        )}
      >
        {/* Header */}
        <div className="flex items-start justify-between gap-3 border-b border-sf-border bg-sf-surface/40 px-6 py-4">
          <div className="flex items-start gap-3">
            <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-brand-500/15 text-brand-300">
              <Bug className="h-[18px] w-[18px]" />
            </div>
            <div>
              <h2 id="report-title" className="text-base font-semibold text-sf-text">
                {t("report.title")}
              </h2>
              {!outcome && <p className="mt-0.5 text-xs text-sf-muted">{t("report.subtitle")}</p>}
            </div>
          </div>
          <div className="flex items-center gap-2">
            {!outcome && hasDraft && (
              <span className="inline-flex items-center gap-1 rounded-full border border-emerald-500/30 bg-emerald-500/10 px-2 py-0.5 text-[11px] text-emerald-300">
                <Check className="h-3 w-3" />
                {t("report.draft.saved")}
              </span>
            )}
            <button
              onClick={close}
              disabled={sending}
              aria-label={t("common.close")}
              className="rounded-md p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text disabled:opacity-50"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {outcome ? (
          <ReportDone outcome={outcome} onClose={close} />
        ) : (
          <>
            <div className="min-h-0 flex-1 overflow-y-auto">
              <div className="grid gap-0 md:grid-cols-[minmax(0,1fr)_300px]">
                {/* ---------------------------------------------------------- form */}
                <div className="space-y-5 px-6 py-5">
                  <div className="grid grid-cols-3 gap-2" role="radiogroup" aria-label={t("report.kind")}>
                    {KINDS.map(({ k, icon: Icon, tone }) => {
                      const on = kind === k;
                      return (
                        <button
                          key={k}
                          role="radio"
                          aria-checked={on}
                          onClick={() => patch({ kind: k })}
                          className={cn(
                            "flex items-start gap-2.5 rounded-xl border p-3 text-left transition",
                            on
                              ? "border-brand-400/70 bg-brand-500/10 ring-1 ring-brand-400/30"
                              : "border-sf-border bg-sf-surface hover:border-sf-muted/40 hover:bg-sf-raised/60",
                          )}
                        >
                          <span className={cn("flex h-7 w-7 shrink-0 items-center justify-center rounded-lg", tone)}>
                            <Icon className="h-4 w-4" />
                          </span>
                          <span className="min-w-0">
                            <span className={cn("block text-sm font-medium", on ? "text-sf-text" : "text-sf-text/90")}>
                              {t(`report.kind.${k}`)}
                            </span>
                            <span className="block text-[11px] leading-snug text-sf-muted">
                              {t(`report.kind.${k}.hint`)}
                            </span>
                          </span>
                        </button>
                      );
                    })}
                  </div>

                  <div className="grid gap-3 sm:grid-cols-[180px_minmax(0,1fr)]">
                    <Field label={t("report.area")}>
                      <select
                        value={area}
                        onChange={(e) => patch({ area: e.target.value })}
                        className={field}
                      >
                        {AREAS.map((a) => (
                          <option key={a} value={a}>
                            {areaLabel(a)}
                          </option>
                        ))}
                      </select>
                    </Field>
                    <Field label={t("report.field.title")} required count={[title.length, 140]}>
                      <input
                        ref={titleRef}
                        value={title}
                        onChange={(e) => patch({ title: e.target.value })}
                        maxLength={140}
                        placeholder={t(`report.ph.title.${kind}`)}
                        className={field}
                      />
                    </Field>
                  </div>

                  <Field label={t(`report.field.description.${kind}`)} required>
                    <textarea
                      value={description}
                      onChange={(e) => patch({ description: e.target.value })}
                      rows={kind === "bug" ? 4 : 7}
                      maxLength={8000}
                      placeholder={t(`report.ph.description.${kind}`)}
                      className={cn(field, "resize-y leading-relaxed")}
                    />
                  </Field>

                  {kind === "bug" && (
                    <div className="space-y-3 rounded-xl border border-sf-border/70 bg-sf-surface/30 p-4">
                      <div className="text-[11px] font-semibold uppercase tracking-wide text-sf-muted">
                        {t("report.bug.more")} <span className="font-normal normal-case">· {t("report.optional")}</span>
                      </div>
                      <Field label={t("report.field.steps")}>
                        <textarea
                          value={steps}
                          onChange={(e) => patch({ steps: e.target.value })}
                          rows={3}
                          maxLength={4000}
                          placeholder={t("report.ph.steps")}
                          className={cn(field, "resize-y leading-relaxed")}
                        />
                      </Field>
                      <div className="grid gap-3 sm:grid-cols-2">
                        <Field label={t("report.field.expected")}>
                          <textarea
                            value={expected}
                            onChange={(e) => patch({ expected: e.target.value })}
                            rows={2}
                            maxLength={2000}
                            className={cn(field, "resize-y")}
                          />
                        </Field>
                        <Field label={t("report.field.actual")}>
                          <textarea
                            value={actual}
                            onChange={(e) => patch({ actual: e.target.value })}
                            rows={2}
                            maxLength={2000}
                            className={cn(field, "resize-y")}
                          />
                        </Field>
                      </div>
                    </div>
                  )}
                </div>

                {/* ---------------------------------------------------------- side */}
                <aside className="space-y-5 border-t border-sf-border bg-sf-surface/30 px-5 py-5 md:border-l md:border-t-0">
                  <section>
                    <div className="mb-2 flex items-center justify-between">
                      <SideTitle>{t("report.images")}</SideTitle>
                      <span className="text-[11px] tabular-nums text-sf-muted">
                        {imageCount}/{MAX_IMAGES}
                      </span>
                    </div>
                    <div className="grid grid-cols-2 gap-2">
                      {snapshot && (
                        <button
                          type="button"
                          onClick={() => patch({ includeSnapshot: !includeSnapshot })}
                          aria-pressed={includeSnapshot}
                          title={t("report.snapshot")}
                          className={cn(
                            "group relative aspect-video overflow-hidden rounded-lg border transition",
                            includeSnapshot ? "border-brand-400/70" : "border-sf-border opacity-50 hover:opacity-80",
                          )}
                        >
                          <img src={snapshot} alt={t("report.snapshot")} className="h-full w-full object-cover" />
                          <span className="absolute inset-x-0 bottom-0 flex items-center gap-1 bg-slate-950/75 px-1.5 py-0.5 text-[10px] text-sf-text">
                            <span
                              className={cn(
                                "flex h-3 w-3 items-center justify-center rounded-sm border",
                                includeSnapshot ? "border-brand-400 bg-brand-500 text-slate-950" : "border-sf-muted",
                              )}
                            >
                              {includeSnapshot && <Check className="h-2.5 w-2.5" strokeWidth={3} />}
                            </span>
                            <span className="truncate">{t("report.snapshot")}</span>
                          </span>
                        </button>
                      )}
                      {shots.map((s) => (
                        <div
                          key={s.id}
                          className="group relative aspect-video overflow-hidden rounded-lg border border-sf-border"
                        >
                          <img src={s.url} alt={s.name} className="h-full w-full object-cover" />
                          <span className="absolute inset-x-0 bottom-0 truncate bg-slate-950/75 px-1.5 py-0.5 text-[10px] text-sf-muted">
                            {s.name}
                          </span>
                          <button
                            onClick={() => patch({ shots: shots.filter((x) => x.id !== s.id) })}
                            aria-label={t("report.images.remove")}
                            className="absolute right-1 top-1 rounded-md bg-slate-950/75 p-1 text-sf-text opacity-0 transition hover:bg-rose-500/90 focus:opacity-100 group-hover:opacity-100"
                          >
                            <X className="h-3 w-3" />
                          </button>
                        </div>
                      ))}
                      {imageCount < MAX_IMAGES && (
                        <button
                          onClick={() => fileRef.current?.click()}
                          className="flex aspect-video flex-col items-center justify-center gap-1 rounded-lg border border-dashed border-sf-border text-sf-muted transition hover:border-brand-400/60 hover:bg-brand-500/5 hover:text-sf-text"
                        >
                          <ImagePlus className="h-4 w-4" />
                          <span className="text-[11px]">{t("report.images.add")}</span>
                        </button>
                      )}
                    </div>
                    <input
                      ref={fileRef}
                      type="file"
                      accept="image/png,image/jpeg,image/webp"
                      multiple
                      hidden
                      onChange={(e) => {
                        void addImages([...(e.target.files ?? [])]);
                        e.target.value = "";
                      }}
                    />
                    <p className="mt-2 text-[11px] text-sf-muted/80">{t("report.images.hint")}</p>
                  </section>

                  <section>
                    <SideTitle>{t("report.logs.title")}</SideTitle>
                    <button
                      type="button"
                      role="switch"
                      aria-checked={includeLogs}
                      onClick={() => patch({ includeLogs: !includeLogs })}
                      className="mt-2 flex w-full items-center gap-3 rounded-lg border border-sf-border bg-sf-surface px-3 py-2.5 text-left hover:bg-sf-raised/60"
                    >
                      <FileText className="h-4 w-4 shrink-0 text-sf-muted" />
                      <span className="min-w-0 flex-1">
                        <span className="block text-xs text-sf-text">{t("report.logs.include")}</span>
                        <span className="block text-[11px] text-sf-muted">
                          {collected ? t("report.logs.lines", { n: collected.logLines }) : "…"}
                        </span>
                      </span>
                      <span
                        className={cn(
                          "relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors",
                          includeLogs ? "bg-brand-500" : "bg-sf-border",
                        )}
                      >
                        <span
                          className={cn(
                            "inline-block h-4 w-4 rounded-full bg-white shadow transition-transform",
                            includeLogs ? "translate-x-[18px]" : "translate-x-0.5",
                          )}
                        />
                      </span>
                    </button>
                  </section>

                  <section>
                    <SideTitle>{t("report.where.title")}</SideTitle>
                    <ul className="mt-2 space-y-2.5 text-[11px] leading-snug">
                      <li className="flex gap-2">
                        <Globe className="mt-0.5 h-3.5 w-3.5 shrink-0 text-sky-300" />
                        <span>
                          <span className="block font-medium text-sf-text">{t("report.where.public")}</span>
                          <span className="text-sf-muted">{t("report.where.public.what")}</span>
                        </span>
                      </li>
                      <li className="flex gap-2">
                        <Lock className="mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-300" />
                        <span>
                          <span className="block font-medium text-sf-text">{t("report.where.private")}</span>
                          <span className="text-sf-muted">{t("report.where.private.what")}</span>
                        </span>
                      </li>
                    </ul>
                    <p className="mt-2.5 rounded-md bg-sf-raised/40 px-2.5 py-2 text-[11px] leading-snug text-sf-muted">
                      {t("report.where.scrub")}
                    </p>
                    <button
                      onClick={() => setShowDetails((v) => !v)}
                      aria-expanded={showDetails}
                      className="mt-2 inline-flex items-center gap-1 text-[11px] font-medium text-brand-300 hover:text-brand-200"
                    >
                      {t("report.details")}
                      <ChevronDown className={cn("h-3.5 w-3.5 transition", showDetails && "rotate-180")} />
                    </button>
                  </section>
                </aside>
              </div>

              {showDetails && (
                <div className="space-y-3 border-t border-sf-border bg-sf-surface/20 px-6 py-4">
                  {!collected ? (
                    <Loader2 className="h-4 w-4 animate-spin text-sf-muted" />
                  ) : (
                    <>
                      <div className="grid gap-3 md:grid-cols-2">
                        <Block
                          title={t("report.details.public")}
                          text={JSON.stringify(collected.publicContext, null, 2)}
                        />
                        <Block
                          title={t("report.details.private")}
                          text={JSON.stringify(collected.context, null, 2)}
                        />
                      </div>
                      {includeLogs && (
                        <Block
                          title={t("report.details.logs", { n: collected.logLines })}
                          text={collected.logs.split("\n").slice(-200).join("\n")}
                        />
                      )}
                    </>
                  )}
                </div>
              )}
            </div>

            {error && (
              <div className="border-t border-rose-500/30 bg-rose-500/10 px-6 py-2 text-xs text-rose-200">
                {error}
              </div>
            )}

            {/* Footer */}
            <div className="flex items-center gap-3 border-t border-sf-border bg-sf-surface/40 px-6 py-3">
              <div className="min-w-0 flex-1 text-[11px] text-sf-muted">
                {missing ? (
                  <span>{missing}</span>
                ) : (
                  <span className="text-emerald-300/90">{t("report.ready")}</span>
                )}
                <span className="hidden text-sf-muted/70 lg:inline"> · {t("report.draft.note")}</span>
              </div>
              {hasDraft && (
                <button
                  onClick={discard}
                  disabled={sending}
                  className={cn(
                    "inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-xs transition disabled:opacity-50",
                    confirmDiscard
                      ? "bg-rose-500/15 text-rose-200 hover:bg-rose-500/25"
                      : "text-sf-muted hover:bg-sf-raised hover:text-sf-text",
                  )}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  {confirmDiscard ? t("report.draft.discard_confirm") : t("report.draft.discard")}
                </button>
              )}
              <button
                onClick={close}
                disabled={sending}
                className="rounded-lg border border-sf-border px-3.5 py-1.5 text-xs text-sf-text hover:bg-sf-raised disabled:opacity-50"
              >
                {t("common.close")}
              </button>
              <button
                onClick={() => void send()}
                disabled={!canSend}
                title={missing ?? undefined}
                className="inline-flex items-center gap-1.5 rounded-lg bg-brand-500 px-4 py-1.5 text-xs font-semibold text-slate-950 shadow-sm hover:bg-brand-400 disabled:cursor-not-allowed disabled:opacity-40"
              >
                {sending ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Send className="h-3.5 w-3.5" />}
                {sending ? t("report.sending") : t("report.send")}
              </button>
            </div>
          </>
        )}
      </motion.div>
    </motion.div>
  );
}

function ReportDone({ outcome, onClose }: { outcome: ReportOutcome; onClose: () => void }) {
  const sent = outcome.status === "sent";
  return (
    <div className="space-y-3 px-6 py-8 text-center">
      <div
        className={cn(
          "mx-auto flex h-12 w-12 items-center justify-center rounded-full",
          sent ? "bg-emerald-500/15 text-emerald-300" : "bg-amber-500/15 text-amber-300",
        )}
      >
        <Check className="h-6 w-6" />
      </div>
      {outcome.status === "sent" ? (
        <>
          <p className="text-sm font-semibold text-sf-text">{t("report.done.sent", { code: outcome.code })}</p>
          <p className="text-xs text-sf-muted">
            {outcome.issueUrl ? t("report.done.issue") : t("report.done.no_issue")}
          </p>
          {outcome.issueUrl && (
            <button
              onClick={() => void api.openExternal(outcome.issueUrl!)}
              className="inline-flex items-center gap-1.5 rounded-lg border border-sf-border px-3 py-1.5 text-xs text-sf-text hover:bg-sf-raised"
            >
              <ExternalLink className="h-3.5 w-3.5" />
              {t("report.done.open_issue")}
            </button>
          )}
        </>
      ) : (
        <>
          <p className="text-sm font-semibold text-sf-text">{t("report.done.queued")}</p>
          <p className="text-xs text-sf-muted">{t(`report.queued.${outcome.reason}`)}</p>
        </>
      )}
      <div>
        <button
          onClick={onClose}
          className="mt-2 rounded-lg bg-brand-500 px-5 py-1.5 text-xs font-semibold text-slate-950 hover:bg-brand-400"
        >
          {t("common.close")}
        </button>
      </div>
    </div>
  );
}

function Field({
  label,
  required,
  count,
  children,
}: {
  label: string;
  required?: boolean;
  count?: [number, number];
  children: React.ReactNode;
}) {
  return (
    <label className="block">
      <span className="mb-1.5 flex items-baseline justify-between gap-2">
        <span className="text-xs font-medium text-sf-text/90">
          {label}
          {required && <span className="ml-0.5 text-brand-300">*</span>}
        </span>
        {count && count[0] > count[1] * 0.7 && (
          <span className="text-[10px] tabular-nums text-sf-muted">
            {count[0]}/{count[1]}
          </span>
        )}
      </span>
      {children}
    </label>
  );
}

function SideTitle({ children }: { children: React.ReactNode }) {
  return <div className="text-[11px] font-semibold uppercase tracking-wide text-sf-muted">{children}</div>;
}

function Block({ title, text }: { title: string; text: string }) {
  return (
    <div className="min-w-0">
      <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-sf-muted">{title}</div>
      <pre className="max-h-56 overflow-auto rounded-lg border border-sf-border bg-slate-950/60 p-2.5 font-mono text-[10px] leading-snug text-sf-muted">
        {text}
      </pre>
    </div>
  );
}
