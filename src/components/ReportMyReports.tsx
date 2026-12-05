import { useEffect, useRef, useState } from "react";
import {
  CheckCircle2,
  ChevronDown,
  ExternalLink,
  Loader2,
  RefreshCw,
  Send,
  ThumbsDown,
  ThumbsUp,
  UserRound,
  Wrench,
} from "lucide-react";
import { api } from "../lib/tauri";
import { intlLocale, t } from "../lib/i18n";
import { cn } from "../lib/cn";
import { reportsToRate, unseenReplies, useReportStore } from "../stores/useReportStore";
import type { MyReport, ReportReply } from "../lib/types";

const formatDateTime = (iso: string) =>
  new Date(iso).toLocaleString(intlLocale(), { dateStyle: "medium", timeStyle: "short" });

const STATUS_TONE: Record<MyReport["status"], string> = {
  open: "border-sky-500/30 bg-sky-500/10 text-sky-300",
  in_progress: "border-amber-500/30 bg-amber-500/10 text-amber-300",
  done: "border-emerald-500/30 bg-emerald-500/10 text-emerald-300",
};

/** A refusal code as text («too_many», «offline», …). */
const errorText = (code: string) => {
  const key = `report.thread.error.${code}`;
  return t(key) === key ? t("report.thread.error.other", { code }) : t(key);
};

/**
 * (#23) «My reports»: what the pilot sent, its state and the conversation
 * with the developer. The pilot can answer, and once a report is resolved,
 * say whether he was satisfied. Opening it marks the answers as read.
 */
export function ReportMyReports() {
  const mine = useReportStore((s) => s.mine);
  const error = useReportStore((s) => s.mineError);
  const [loading, setLoading] = useState(false);
  const [openId, setOpenId] = useState<number | null>(null);

  const reload = async () => {
    setLoading(true);
    await useReportStore.getState().loadMine();
    setLoading(false);
  };

  useEffect(() => {
    void (async () => {
      await reload();
      // The first report with news opens by itself: a new answer, else one
      // resolved and waiting for the pilot's verdict.
      const list = useReportStore.getState().mine;
      const first = unseenReplies(list)[0]?.report ?? reportsToRate(list)[0];
      if (first) setOpenId(first.id);
      void useReportStore.getState().markAllSeen();
    })();
  }, []);

  return (
    <div className="min-h-0 flex-1 overflow-y-auto px-6 py-5">
      <div className="mb-3 flex items-center justify-between gap-3">
        <p className="text-xs text-sf-muted">{t("report.mine.hint")}</p>
        <button
          onClick={() => void reload()}
          disabled={loading}
          aria-label={t("report.mine.reload")}
          title={t("report.mine.reload")}
          className="rounded-md p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text disabled:opacity-50"
        >
          <RefreshCw className={cn("h-3.5 w-3.5", loading && "animate-spin")} />
        </button>
      </div>

      {mine === null ? (
        error ? (
          <p className="rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-200">
            {t(`report.mine.error.${error}`) === `report.mine.error.${error}`
              ? t("report.mine.error.other", { code: error })
              : t(`report.mine.error.${error}`)}
          </p>
        ) : (
          <div className="flex justify-center py-10 text-sf-muted">
            <Loader2 className="h-5 w-5 animate-spin" />
          </div>
        )
      ) : mine.length === 0 ? (
        <p className="py-10 text-center text-sm text-sf-muted">{t("report.mine.empty")}</p>
      ) : (
        <ul className="space-y-2">
          {mine.map((r) => (
            <ReportItem
              key={r.id}
              report={r}
              open={openId === r.id}
              onToggle={() => setOpenId(openId === r.id ? null : r.id)}
            />
          ))}
        </ul>
      )}
    </div>
  );
}

function ReportItem({ report: r, open, onToggle }: { report: MyReport; open: boolean; onToggle: () => void }) {
  const unread = r.replies.some((x) => x.author !== "pilot" && !x.seenAt);
  const toRate = r.status === "done" && !r.rating && !r.isTest;
  return (
    <li
      className={cn(
        "overflow-hidden rounded-xl border bg-sf-surface",
        toRate ? "border-emerald-500/40" : "border-sf-border",
      )}
    >
      <button
        onClick={onToggle}
        aria-expanded={open}
        className="flex w-full items-center gap-3 px-4 py-3 text-left hover:bg-sf-raised/40"
      >
        <span className="min-w-0 flex-1">
          <span className="flex flex-wrap items-center gap-2">
            <span className="font-mono text-[11px] text-sf-muted">{r.code}</span>
            <span className={cn("rounded-full border px-2 py-px text-[10px]", STATUS_TONE[r.status])}>
              {t(`report.status.${r.status}`)}
            </span>
            {r.isTest && (
              <span className="rounded-full border border-fuchsia-500/30 bg-fuchsia-500/10 px-2 py-px text-[10px] text-fuchsia-300">
                {t("report.test")}
              </span>
            )}
            {toRate && (
              <span className="rounded-full bg-emerald-500 px-2 py-px text-[10px] font-semibold text-emerald-950">
                {t("report.rate.badge")}
              </span>
            )}
            {r.rating && (
              <span
                className={cn(
                  "inline-flex items-center gap-1 rounded-full px-2 py-px text-[10px]",
                  r.rating === "satisfied" ? "bg-emerald-500/10 text-emerald-300" : "bg-rose-500/10 text-rose-300",
                )}
              >
                {r.rating === "satisfied" ? <ThumbsUp className="h-3 w-3" /> : <ThumbsDown className="h-3 w-3" />}
                {t(`report.rate.${r.rating}`)}
              </span>
            )}
            {unread && <span className="h-2 w-2 rounded-full bg-brand-400" aria-label={t("report.mine.new")} />}
          </span>
          <span className="mt-1 block truncate text-sm text-sf-text">{r.title}</span>
          <span className="mt-0.5 block text-[11px] text-sf-muted">
            {t(`report.kind.${r.kind}`)} · {formatDateTime(r.createdAt)}
            {r.replies.length > 0 && ` · ${t("report.mine.replies", { n: r.replies.length })}`}
          </span>
        </span>
        <ChevronDown className={cn("h-4 w-4 shrink-0 text-sf-muted transition-transform", open && "rotate-180")} />
      </button>

      {open && (
        <div className="border-t border-sf-border bg-sf-bg/40">
          <Thread report={r} />
          {(r.status === "done" || r.rating) && !r.isTest && <RatePanel report={r} />}
          <Composer report={r} />
          {r.issueUrl && (
            <div className="px-4 pb-3">
              <button
                onClick={() => void api.openExternal(r.issueUrl!)}
                className="inline-flex items-center gap-1.5 text-[11px] text-sf-muted hover:text-sf-text"
              >
                <ExternalLink className="h-3 w-3" />
                {t("report.done.open_issue")}
              </button>
            </div>
          )}
        </div>
      )}
    </li>
  );
}

/** A centred line in the conversation (sent, resolved). */
function Milestone({ children, tone }: { children: React.ReactNode; tone?: "done" }) {
  return (
    <div className="flex items-center gap-2 py-1 text-[10px] text-sf-muted">
      <span className="h-px flex-1 bg-sf-border" />
      <span className={cn("inline-flex items-center gap-1", tone === "done" && "font-medium text-emerald-300")}>
        {tone === "done" && <CheckCircle2 className="h-3 w-3" />}
        {children}
      </span>
      <span className="h-px flex-1 bg-sf-border" />
    </div>
  );
}

function Bubble({ reply }: { reply: ReportReply }) {
  const mine = reply.author === "pilot";
  return (
    <div className={cn("flex items-end gap-2", mine && "flex-row-reverse")}>
      <span
        className={cn(
          "flex h-7 w-7 shrink-0 items-center justify-center rounded-full ring-1",
          mine ? "bg-sf-raised text-sf-muted ring-sf-border" : "bg-brand-500/15 text-brand-300 ring-brand-500/30",
        )}
      >
        {mine ? <UserRound className="h-3.5 w-3.5" /> : <Wrench className="h-3.5 w-3.5" />}
      </span>
      <div className={cn("max-w-[78%]", mine && "text-right")}>
        <p className={cn("mb-0.5 text-[10px]", mine ? "text-sf-muted" : "text-brand-300")}>
          {mine ? t("report.thread.you") : t("report.mine.developer")} · {formatDateTime(reply.createdAt)}
        </p>
        <div
          className={cn(
            "inline-block whitespace-pre-wrap rounded-2xl px-3 py-2 text-left text-xs leading-relaxed text-sf-text",
            mine ? "rounded-br-md bg-sf-raised" : "rounded-bl-md border border-brand-500/20 bg-brand-500/10",
          )}
        >
          {reply.body}
        </div>
      </div>
    </div>
  );
}

/** The conversation, in order, with «sent» and «resolved» marks. */
function Thread({ report: r }: { report: MyReport }) {
  type Entry = { at: string; reply?: ReportReply; done?: true; reopened?: true };
  const entries: Entry[] = r.replies.map((x) => ({ at: x.createdAt, reply: x }));
  if (r.status === "done" && r.doneAt) entries.push({ at: r.doneAt, done: true });
  if (r.status !== "done" && r.rating === "unsatisfied" && r.ratedAt) entries.push({ at: r.ratedAt, reopened: true });
  entries.sort((a, b) => a.at.localeCompare(b.at));
  return (
    <div className="space-y-2.5 px-4 py-3">
      <Milestone>{t("report.thread.sent", { at: formatDateTime(r.createdAt) })}</Milestone>
      {r.replies.length === 0 && r.status !== "done" && (
        <p className="py-1 text-center text-[11px] text-sf-muted">{t("report.mine.no_replies")}</p>
      )}
      {entries.map((e) =>
        e.reply ? (
          <Bubble key={e.reply.id} reply={e.reply} />
        ) : e.reopened ? (
          <Milestone key="reopened">{t("report.thread.reopened", { at: formatDateTime(e.at) })}</Milestone>
        ) : (
          <Milestone key="done" tone="done">
            {t("report.thread.resolved", { at: formatDateTime(e.at) })}
          </Milestone>
        ),
      )}
    </div>
  );
}

/** Resolved: was the pilot satisfied? Once answered, his verdict. */
function RatePanel({ report: r }: { report: MyReport }) {
  const [choice, setChoice] = useState<boolean | null>(null);
  const [comment, setComment] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (r.rating) {
    const good = r.rating === "satisfied";
    return (
      <div className="px-4 pb-3">
        <div
          className={cn(
            "flex items-start gap-3 rounded-xl px-3 py-2.5 ring-1",
            good ? "bg-emerald-500/10 ring-emerald-500/25" : "bg-rose-500/10 ring-rose-500/25",
          )}
        >
          <span className={cn("mt-0.5", good ? "text-emerald-300" : "text-rose-300")}>
            {good ? <ThumbsUp className="h-4 w-4" /> : <ThumbsDown className="h-4 w-4" />}
          </span>
          <div className="min-w-0 text-xs">
            <p className="font-medium text-sf-text">
              {t(good ? "report.rate.given_satisfied" : "report.rate.given_unsatisfied")}
            </p>
            {r.ratingComment && <p className="mt-0.5 whitespace-pre-wrap text-sf-muted">«{r.ratingComment}»</p>}
            <p className="mt-0.5 text-[10px] text-sf-muted">
              {t(!good && r.status !== "done" ? "report.rate.reopened" : "report.rate.thanks")}
            </p>
          </div>
        </div>
      </div>
    );
  }

  const submit = async () => {
    if (choice === null) return;
    setBusy(true);
    setError(null);
    try {
      await useReportStore.getState().rate(r.id, choice, comment.trim() || null);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const option = (value: boolean) => {
    const active = choice === value;
    return (
      <button
        type="button"
        onClick={() => setChoice(value)}
        aria-pressed={active}
        className={cn(
          "flex flex-1 items-center justify-center gap-2 rounded-lg border px-3 py-2 text-xs font-medium transition-colors",
          active
            ? value
              ? "border-emerald-400 bg-emerald-500/20 text-emerald-200"
              : "border-rose-400 bg-rose-500/20 text-rose-200"
            : "border-sf-border bg-sf-surface text-sf-text hover:bg-sf-raised",
        )}
      >
        {value ? <ThumbsUp className="h-4 w-4" /> : <ThumbsDown className="h-4 w-4" />}
        {t(value ? "report.rate.yes" : "report.rate.no")}
      </button>
    );
  };

  return (
    <div className="px-4 pb-3">
      <div className="rounded-xl bg-gradient-to-br from-emerald-500/15 via-sf-surface to-sf-surface p-3 ring-1 ring-emerald-500/30">
        <p className="text-sm font-semibold text-sf-text">{t("report.rate.question")}</p>
        <p className="mt-0.5 text-[11px] text-sf-muted">{t("report.rate.hint")}</p>
        <div className="mt-2.5 flex gap-2">
          {option(true)}
          {option(false)}
        </div>
        {choice !== null && (
          <>
            <textarea
              value={comment}
              onChange={(e) => setComment(e.target.value)}
              maxLength={1000}
              rows={2}
              placeholder={t(choice ? "report.rate.comment_good" : "report.rate.comment_bad")}
              className="mt-2.5 w-full resize-none rounded-lg border border-sf-border bg-sf-bg px-3 py-2 text-xs text-sf-text placeholder:text-sf-muted focus:border-brand-500 focus:outline-none"
            />
            <div className="mt-2 flex items-center justify-end gap-2">
              {error && <span className="mr-auto text-[11px] text-rose-300">{errorText(error)}</span>}
              <button
                type="button"
                onClick={() => void submit()}
                disabled={busy}
                className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-500 px-3 py-1.5 text-xs font-semibold text-emerald-950 hover:bg-emerald-400 disabled:opacity-50"
              >
                {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                {t("report.rate.send")}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}

/** The pilot's answer box (Ctrl+Enter sends). */
function Composer({ report: r }: { report: MyReport }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ref = useRef<HTMLTextAreaElement>(null);

  const send = async () => {
    const body = text.trim();
    if (!body || busy) return;
    setBusy(true);
    setError(null);
    try {
      await useReportStore.getState().sendMessage(r.id, body);
      setText("");
      ref.current?.focus();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="px-4 pb-3">
      <div className="flex items-end gap-2 rounded-xl border border-sf-border bg-sf-surface p-1.5 focus-within:border-brand-500/60">
        <textarea
          ref={ref}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
              e.preventDefault();
              void send();
            }
          }}
          maxLength={4000}
          rows={2}
          aria-label={t("report.thread.placeholder")}
          placeholder={t(r.status === "done" ? "report.thread.placeholder_done" : "report.thread.placeholder")}
          className="min-h-[2.5rem] flex-1 resize-none bg-transparent px-2 py-1.5 text-xs text-sf-text placeholder:text-sf-muted focus:outline-none"
        />
        <button
          type="button"
          onClick={() => void send()}
          disabled={busy || !text.trim()}
          aria-label={t("report.thread.send")}
          title={t("report.thread.send_hint")}
          className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-lg bg-brand-500 px-3 text-xs font-semibold text-white hover:bg-brand-400 disabled:opacity-40"
        >
          {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Send className="h-3.5 w-3.5" />}
          {t("report.thread.send")}
        </button>
      </div>
      {error && <p className="mt-1 text-[11px] text-rose-300">{errorText(error)}</p>}
      <p className="mt-1 px-1 text-[10px] text-sf-muted">{t("report.thread.private")}</p>
    </div>
  );
}
