import { useEffect, useRef, useState } from "react";
import { Camera, ChevronDown, LogOut, PencilLine, Trophy, Users } from "lucide-react";
import type { PilotProfile } from "../lib/types";
import { usePilotStore } from "../stores/usePilotStore";
import { useCrewStore } from "../stores/useCrewStore";
import { useCrewActivityStore } from "../stores/useCrewActivityStore";
import { t } from "../lib/i18n";
import { signOutWithConfirm } from "../lib/signOut";
import {
  loadAvatar,
  saveAvatar,
  subscribeAvatar,
} from "../lib/avatarStore";
import { AchievementsModal } from "./AchievementsModal";

/**
 * (v6.1 #30) Pilot badge — lives in the GLOBAL header (to the right of the
 * Downloads button) so the level/avatar shows on ALL screens, not
 * just in the Hangar. Opens a menu with an editable photo + level/XP. The avatar
 * persists locally + in the cloud (only the photo, via Supabase — see avatarStore).
 */
export function PilotBadge() {
  const profile = usePilotStore((s) => s.profile);

  useEffect(() => {
    void usePilotStore.getState().load();
  }, []);

  if (!profile) return null;
  return <PilotMenu profile={profile} />;
}

function PilotMenu({ profile }: { profile: PilotProfile }) {
  const [open, setOpen] = useState(false);
  // (v7) Achievements panel opened from the profile.
  const [achOpen, setAchOpen] = useState(false);
  const [avatar, setAvatar] = useState<string | null>(null);
  // (04/12) Friend requests waiting for an answer.
  const incoming = useCrewStore((s) => s.crew?.friends.filter((f) => f.status === "incoming").length ?? 0);
  const fileRef = useRef<HTMLInputElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  // (v6.1 #30) Local + cloud avatar: initial load + subscription to changes
  // (e.g. the photo came down from another PC via Supabase).
  useEffect(() => {
    loadAvatar(profile.identity).then(setAvatar).catch(() => {});
    return subscribeAvatar(profile.identity, setAvatar);
  }, [profile.identity]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  const onPick = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      const url = String(reader.result);
      setAvatar(url);
      // Persists locally + uploads to the cloud (only the photo).
      void saveAvatar(profile.identity, url);
    };
    reader.readAsDataURL(file);
  };

  const pct =
    profile.xpForNext > 0
      ? Math.min(100, Math.round((profile.xpInLevel / profile.xpForNext) * 100))
      : 0;

  return (
    <div className="relative" ref={menuRef}>
      <button
        onClick={() => setOpen((v) => !v)}
        className="relative flex h-8 items-center gap-2 rounded-lg border border-sf-border bg-sf-surface pl-0.5 pr-2 hover:border-brand-500/40"
      >
        <Avatar avatar={avatar} name={profile.pilotName} size={26} />
        <div className="hidden text-left sm:block">
          <div className="text-xs font-semibold leading-tight text-sf-text">
            {profile.name}
          </div>
          <div className="text-[11px] leading-tight text-brand-300">
            {t("hangar.profile.level", { n: String(profile.level) })}
          </div>
        </div>
        <ChevronDown className="h-3.5 w-3.5 text-sf-muted" />
        {incoming > 0 && <span className="absolute -right-1 -top-1 h-2.5 w-2.5 rounded-full bg-brand-400 ring-2 ring-sf-bg" />}
      </button>

      {open && (
        <div className="absolute right-0 z-50 mt-2 w-64 rounded-2xl border border-sf-border bg-sf-bg p-4 shadow-2xl ring-1 ring-sf-border">
          <div className="flex flex-col items-center">
            <div className="relative">
              <Avatar avatar={avatar} name={profile.pilotName} size={64} />
              <button
                onClick={() => fileRef.current?.click()}
                title={t("hangar.profile.change_photo")}
                className="absolute -bottom-1 -right-1 rounded-full border border-sf-border bg-sf-raised p-1.5 text-sf-text/90 hover:bg-sf-border"
              >
                <Camera className="h-3 w-3" />
              </button>
              <input
                ref={fileRef}
                type="file"
                accept="image/*"
                className="hidden"
                onChange={onPick}
              />
            </div>
            <div className="mt-2 text-sm font-semibold text-sf-text">
              {profile.name}
            </div>
            <div className="flex items-center gap-3">
              <button
                onClick={() => fileRef.current?.click()}
                className="text-[11px] text-brand-300 hover:text-brand-200"
              >
                {t("hangar.profile.change_photo")}
              </button>
              {/* (04/12) The pilot's own name. */}
              <button
                onClick={() => {
                  setOpen(false);
                  usePilotStore.getState().openEdit();
                }}
                className="inline-flex items-center gap-1 text-[11px] text-brand-300 hover:text-brand-200"
              >
                <PencilLine className="h-3 w-3" />
                {t("pilot.name.change")}
              </button>
            </div>
          </div>

          {/* Level + XP */}
          <div className="mt-4 rounded-xl border border-sf-border bg-sf-surface p-3">
            <div className="flex items-center justify-between text-xs">
              <span className="font-semibold text-sf-text">
                {t("hangar.profile.level", { n: String(profile.level) })}
              </span>
              <span className="text-sf-muted">
                {profile.xpInLevel.toLocaleString("en-US")} /{" "}
                {profile.xpForNext.toLocaleString("en-US")} XP
              </span>
            </div>
            <div className="mt-2 h-2 overflow-hidden rounded-full bg-sf-raised">
              <div
                className="h-full bg-gradient-to-r from-brand-500 to-brand-400"
                style={{ width: `${pct}%` }}
              />
            </div>
            <div className="mt-1.5 text-[11px] text-sf-muted">
              {t("hangar.profile.to_next", {
                n: Math.max(
                  0,
                  profile.xpForNext - profile.xpInLevel,
                ).toLocaleString("en-US"),
              })}
            </div>
          </div>

          <div className="mt-3 grid grid-cols-2 gap-2 text-center">
            <div className="rounded-lg bg-sf-surface p-2">
              <div className="text-sm font-semibold text-sf-text">
                {profile.totalXp.toLocaleString("en-US")}
              </div>
              <div className="text-[11px] uppercase tracking-wide text-sf-muted">
                {t("hangar.profile.total_xp")}
              </div>
            </div>
            <div className="rounded-lg bg-sf-surface p-2">
              <div className="text-sm font-semibold text-sf-text">
                {profile.flightsScored.toLocaleString("en-US")}
              </div>
              <div className="text-[11px] uppercase tracking-wide text-sf-muted">
                {t("hangar.profile.flights")}
              </div>
            </div>
          </div>

          {/* (v7) Access to Achievements — the natural place: the pilot's profile. */}
          <button
            onClick={() => {
              setOpen(false);
              setAchOpen(true);
            }}
            className="mt-3 inline-flex w-full items-center justify-center gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs font-semibold text-amber-200 transition-colors hover:border-amber-500/50 hover:bg-amber-500/15"
          >
            <Trophy className="h-4 w-4" />
            {t("ach.open")}
          </button>

          {/* (04/12) Friends: their activity and requests (header panel). */}
          <button
            onClick={() => {
              setOpen(false);
              useCrewActivityStore.getState().setPanelOpen(true);
            }}
            className="mt-2 inline-flex w-full items-center justify-center gap-2 rounded-lg border border-sf-border bg-sf-surface px-3 py-2 text-xs font-semibold text-sf-text transition-colors hover:border-brand-500/40"
          >
            <Users className="h-4 w-4" />
            {t("crew.open")}
            {incoming > 0 && (
              <span className="rounded-full bg-brand-500 px-1.5 text-[10px] font-bold text-white">{incoming}</span>
            )}
          </button>

          {/* (05/12) Sign out on this PC: frees its licence slot. */}
          <button
            onClick={() => {
              setOpen(false);
              void signOutWithConfirm();
            }}
            className="mt-2 inline-flex w-full items-center justify-center gap-2 rounded-lg px-3 py-1.5 text-[11px] font-medium text-sf-muted transition-colors hover:bg-rose-500/10 hover:text-rose-200"
          >
            <LogOut className="h-3.5 w-3.5" />
            {t("settings.account.sign_out")}
          </button>
        </div>
      )}

      {achOpen && <AchievementsModal onClose={() => setAchOpen(false)} />}
    </div>
  );
}

export function Avatar({
  avatar,
  name,
  size,
}: {
  avatar: string | null;
  /** The pilot's own name: its first letter when there is no photo. */
  name: string | null;
  size: number;
}) {
  if (avatar) {
    return (
      <img
        src={avatar}
        alt=""
        style={{ width: size, height: size }}
        className="rounded-full object-cover ring-2 ring-brand-500/40"
      />
    );
  }
  const initials = (name?.trim().charAt(0) || "P").toLocaleUpperCase();
  return (
    <span
      style={{ width: size, height: size, fontSize: size * 0.4 }}
      className="flex items-center justify-center rounded-full bg-gradient-to-br from-brand-500 to-brand-700 font-bold text-white ring-2 ring-brand-500/40"
    >
      {initials}
    </span>
  );
}
