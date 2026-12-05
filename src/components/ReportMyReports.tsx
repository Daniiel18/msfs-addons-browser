import { useEffect, useState } from "react";
import { ChevronDown, ExternalLink, Loader2, MessageSquareReply, RefreshCw } from "lucide-react";
import { api } from "../lib/tauri";
import { intlLocale, t } from "../lib/i18n";
import { cn } from "../lib/cn";
import { unseenReplies, useReportStore } from "../stores/useReportStore";
import type { MyReport } from "../lib/types";

const formatDateTime = (iso: string) =>
  new Date(iso).toLocaleString(intlLocale(), { dateStyle: "medium", timeStyle: "short" });

const STATUS_TONE: Record<MyReport["status"], string> = {
  open: "border-sky-500/30 bg-sky-500/10 text-sky-300",
  in_progress: "border-amber-500/30 bg-amber-500/10 text-amber-300",
  done: "border-emerald-500/30 bg-emerald-500/10 text-emerald-300",
};

/**
 * (#23) «My reports»: what the pilot sent, its state and the developer's
 * answers. Opening it marks the answers as read.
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
      // The first report with a new answer opens by itself.
      const first = unseenReplies(useReportStore.getState().mine)[0];
      if (first) setOpenId(first.report.id);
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
          {mine.map((r) => {
            const open = openId === r.id;
            const unread = r.replies.some((x) => !x.seenAt);
            return (
              <li key={r.id} className="overflow-hidden rounded-xl border border-sf-border bg-sf-surface">
                <button
                  onClick={() => setOpenId(open ? null : r.id)}
                  aria-expanded={open}
                  className="flex w-full items-center gap-3 px-4 py-3 text-left hover:bg-sf-raised/40"
                >
                  <span className="min-w-0 flex-1">
                    <span className="flex items-center gap-2">
                      <span className="font-mono text-[11px] text-sf-muted">{r.code}</span>
                      <span className={cn("rounded-full border px-2 py-px text-[10px]", STATUS_TONE[r.status])}>
                        {t(`report.status.${r.status}`)}
                      </span>
                      {r.isTest && (
                        <span className="rounded-full border border-fuchsia-500/30 bg-fuchsia-500/10 px-2 py-px text-[10px] text-fuchsia-300">
                          {t("report.test")}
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
                  <div className="space-y-2 border-t border-sf-border px-4 py-3">
                    {r.replies.length === 0 ? (
                      <p className="text-xs text-sf-muted">{t("report.mine.no_replies")}</p>
                    ) : (
                      r.replies.map((x) => (
                        <div key={x.id} className="rounded-lg border border-brand-500/20 bg-brand-500/5 px-3 py-2">
                          <p className="mb-1 flex items-center gap-1.5 text-[11px] text-brand-300">
                            <MessageSquareReply className="h-3.5 w-3.5" />
                            {t("report.mine.developer")} · {formatDateTime(x.createdAt)}
                          </p>
                          <p className="whitespace-pre-wrap text-xs leading-relaxed text-sf-text">{x.body}</p>
                        </div>
                      ))
                    )}
                    {r.issueUrl && (
                      <button
                        onClick={() => void api.openExternal(r.issueUrl!)}
                        className="inline-flex items-center gap-1.5 text-[11px] text-sf-muted hover:text-sf-text"
                      >
                        <ExternalLink className="h-3 w-3" />
                        {t("report.done.open_issue")}
                      </button>
                    )}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
