import { useEffect, useState } from "react";
import { Check, Copy, Loader2, RefreshCw, UserMinus, UserPlus, X } from "lucide-react";
import { t } from "../lib/i18n";
import { cn } from "../lib/cn";
import { useCrewStore } from "../stores/useCrewStore";
import { useConfirmStore } from "../stores/useConfirmStore";
import type { CrewFriend } from "../lib/types";

/** The code as it is read aloud: two groups of four. */
const pretty = (code: string) => (code.length === 8 ? `${code.slice(0, 4)}-${code.slice(4)}` : code);

/**
 * (04/12) Crew VS friends: the pilot's friend code, adding a friend by his
 * code, answering requests and removing friends. Only friends see each
 * other's duels, photo and live position.
 */
export function CrewSettings() {
  const crew = useCrewStore((s) => s.crew);
  const error = useCrewStore((s) => s.error);
  const loading = useCrewStore((s) => s.loading);
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState(false);
  const [added, setAdded] = useState(false);

  useEffect(() => {
    void useCrewStore.getState().load();
  }, []);

  const add = async () => {
    if (!code.trim()) return;
    setBusy(true);
    setAdded(false);
    const ok = await useCrewStore.getState().add(code);
    setBusy(false);
    if (ok) {
      setCode("");
      setAdded(true);
    }
  };

  const copy = async () => {
    if (!crew) return;
    try {
      await navigator.clipboard.writeText(pretty(crew.code));
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      /* ignore */
    }
  };

  const incoming = crew?.friends.filter((f) => f.status === "incoming") ?? [];
  const accepted = crew?.friends.filter((f) => f.status === "accepted") ?? [];
  const outgoing = crew?.friends.filter((f) => f.status === "outgoing") ?? [];

  return (
    <div className="space-y-3">
      <p className="text-[11px] leading-relaxed text-sf-muted">{t("crew.intro")}</p>

      {/* My code */}
      <div className="flex items-center justify-between gap-3 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5">
        <div className="min-w-0">
          <div className="text-xs text-sf-text">{t("crew.my_code")}</div>
          <p className="mt-0.5 text-[11px] text-sf-muted">{t("crew.my_code.hint")}</p>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {crew ? (
            <span className="rounded-md border border-brand-500/30 bg-brand-500/10 px-2.5 py-1 font-mono text-sm tracking-wider text-brand-200">
              {pretty(crew.code)}
            </span>
          ) : loading ? (
            <Loader2 className="h-4 w-4 animate-spin text-sf-muted" />
          ) : null}
          <button
            onClick={() => void copy()}
            disabled={!crew}
            aria-label={t("crew.copy")}
            title={t("crew.copy")}
            className="rounded-md p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text disabled:opacity-40"
          >
            {copied ? <Check className="h-3.5 w-3.5 text-emerald-400" /> : <Copy className="h-3.5 w-3.5" />}
          </button>
          <button
            onClick={() => void useCrewStore.getState().load()}
            disabled={loading}
            aria-label={t("crew.reload")}
            title={t("crew.reload")}
            className="rounded-md p-1.5 text-sf-muted hover:bg-sf-raised hover:text-sf-text disabled:opacity-40"
          >
            <RefreshCw className={cn("h-3.5 w-3.5", loading && "animate-spin")} />
          </button>
        </div>
      </div>

      {/* Add a friend */}
      <form
        className="flex items-center gap-2 rounded-md border border-sf-border bg-sf-surface px-3 py-2.5"
        onSubmit={(e) => {
          e.preventDefault();
          void add();
        }}
      >
        <label htmlFor="crew-add-code" className="sr-only">
          {t("crew.add.label")}
        </label>
        <input
          id="crew-add-code"
          value={code}
          onChange={(e) => {
            setCode(e.target.value.toUpperCase());
            setAdded(false);
          }}
          maxLength={12}
          placeholder={t("crew.add.placeholder")}
          className="min-w-0 flex-1 rounded-md border border-sf-border bg-sf-bg px-2.5 py-1.5 font-mono text-xs tracking-wider text-sf-text outline-none focus:border-brand-500"
        />
        <button
          type="submit"
          disabled={busy || !code.trim()}
          className="inline-flex items-center gap-1.5 rounded-md bg-brand-500 px-3 py-1.5 text-xs font-medium text-white hover:bg-brand-400 disabled:opacity-50"
        >
          {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <UserPlus className="h-3.5 w-3.5" />}
          {t("crew.add")}
        </button>
      </form>
      {added && <p className="text-[11px] text-emerald-300">{t("crew.add.sent")}</p>}
      {error && (
        <p className="text-[11px] text-amber-300">
          {t(`crew.err.${error}`) === `crew.err.${error}` ? t("crew.err.other") : t(`crew.err.${error}`)}
        </p>
      )}

      {incoming.length > 0 && (
        <FriendList title={t("crew.incoming")} friends={incoming}>
          {(f) => (
            <>
              <button
                onClick={() => void useCrewStore.getState().respond(f.identity, true)}
                className="inline-flex items-center gap-1 rounded-md bg-emerald-500/15 px-2 py-1 text-[11px] text-emerald-200 hover:bg-emerald-500/25"
              >
                <Check className="h-3 w-3" />
                {t("crew.accept")}
              </button>
              <button
                onClick={() => void useCrewStore.getState().respond(f.identity, false)}
                aria-label={t("crew.decline")}
                title={t("crew.decline")}
                className="rounded-md p-1 text-sf-muted hover:bg-sf-raised hover:text-sf-text"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </>
          )}
        </FriendList>
      )}

      <FriendList title={t("crew.friends")} friends={accepted} empty={t("crew.friends.empty")}>
        {(f) => <RemoveButton friend={f} />}
      </FriendList>

      {outgoing.length > 0 && (
        <FriendList title={t("crew.outgoing")} friends={outgoing}>
          {(f) => <RemoveButton friend={f} withdraw />}
        </FriendList>
      )}
    </div>
  );
}

function FriendList({
  title,
  friends,
  empty,
  children,
}: {
  title: string;
  friends: CrewFriend[];
  empty?: string;
  children: (f: CrewFriend) => React.ReactNode;
}) {
  return (
    <div className="rounded-md border border-sf-border bg-sf-surface">
      <div className="border-b border-sf-border px-3 py-2 text-[11px] font-medium uppercase tracking-wide text-sf-muted">
        {title}
      </div>
      {friends.length === 0 ? (
        <p className="px-3 py-3 text-[11px] text-sf-muted">{empty}</p>
      ) : (
        <ul className="divide-y divide-sf-border">
          {friends.map((f) => (
            <li key={f.identity} className="flex items-center justify-between gap-3 px-3 py-2">
              <span className="min-w-0 truncate text-xs text-sf-text">
                {f.name ? t("pilot.captain", { name: f.name }) : t("pilot.guest")}
              </span>
              <span className="flex shrink-0 items-center gap-1.5">{children(f)}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function RemoveButton({ friend, withdraw }: { friend: CrewFriend; withdraw?: boolean }) {
  const label = t(withdraw ? "crew.withdraw" : "crew.remove");
  return (
    <button
      onClick={async () => {
        if (!withdraw) {
          const choice = await useConfirmStore.getState().ask({
            title: t("crew.remove.confirm_title"),
            lines: [t("crew.remove.confirm_body", { name: friend.name ?? "" })],
            confirmLabel: t("crew.remove"),
            tone: "danger",
          });
          if (choice !== "confirm") return;
        }
        await useCrewStore.getState().remove(friend.identity);
      }}
      aria-label={label}
      title={label}
      className="rounded-md p-1 text-sf-muted hover:bg-sf-raised hover:text-red-300"
    >
      <UserMinus className="h-3.5 w-3.5" />
    </button>
  );
}
