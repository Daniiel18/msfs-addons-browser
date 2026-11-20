import { useEffect, useState } from "react";
import { api } from "./tauri";

/**
 * (v4.25.0) Shared hook for Community package thumbnails.
 *
 * Before it lived duplicated inside AddonsView; now it is consumed by the
 * grid's cards, the Link Map's nodes and the map's popover. The
 * cache is module-level (it survives remounts) and stores `null`
 * for packages without an image — so we do not retry on every render.
 */
const thumbnailCache = new Map<string, string | null>();

// (v4.26.0) Live invalidation: when the backend downloads new
// images from Wikipedia (thumbs://updated event), we clear the cache and
// notify all mounted hooks so they re-request their thumbnail.
let generation = 0;
const listeners = new Set<() => void>();

export function clearThumbnailCache(): void {
  thumbnailCache.clear();
  generation += 1;
  for (const l of listeners) l();
}

export function useThumbnail(
  folderName: string,
  skip: boolean = false,
): string | null {
  const cached = thumbnailCache.get(folderName);
  const [src, setSrc] = useState<string | null>(cached ?? null);
  const [gen, setGen] = useState(generation);
  useEffect(() => {
    const onInvalidate = () => setGen(generation);
    listeners.add(onInvalidate);
    return () => {
      listeners.delete(onInvalidate);
    };
  }, []);
  useEffect(() => {
    // If the caller says "skip" (placeholder/test title), we do not
    // even try to load the thumbnail. We cache null to
    // avoid retries.
    if (skip) {
      thumbnailCache.set(folderName, null);
      setSrc(null);
      return;
    }
    if (thumbnailCache.has(folderName)) {
      setSrc(thumbnailCache.get(folderName) ?? null);
      return;
    }
    let cancelled = false;
    api
      .packageThumbnail(folderName)
      .then((dataUrl) => {
        if (cancelled) return;
        // Anti-placeholder heuristic: if the data URL is very small
        // (<3 KB of base64 ≈ <2 KB of real image), it is probably
        // a generic "PLACEHOLDER" PNG that the dev left as a
        // marker. We cache null and render the category
        // icon instead.
        const looksTiny = dataUrl !== null && dataUrl.length < 3000;
        const finalUrl = looksTiny ? null : dataUrl;
        thumbnailCache.set(folderName, finalUrl);
        setSrc(finalUrl);
      })
      .catch(() => {
        if (cancelled) return;
        thumbnailCache.set(folderName, null);
        setSrc(null);
      });
    return () => {
      cancelled = true;
    };
  }, [folderName, skip, gen]);
  return src;
}
