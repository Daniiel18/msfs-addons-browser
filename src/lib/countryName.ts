import { getActiveLocale } from "./i18n";

// (v4.11.0) ISO-2 → readable country name with the browser's native API, with no
// extra dataset, in the app's language.
let REGION_DN: Intl.DisplayNames | null | undefined;

export function countryName(iso?: string | null): string | null {
  if (!iso) return null;
  try {
    if (REGION_DN === undefined) {
      REGION_DN = new Intl.DisplayNames([getActiveLocale()], { type: "region" });
    }
    return REGION_DN?.of(iso.toUpperCase()) ?? iso;
  } catch {
    return iso;
  }
}
