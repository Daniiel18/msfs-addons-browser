/**
 * (v4.26.0) Disambiguation of duplicate addon titles.
 *
 * Several packages may declare the SAME title in their manifest:
 *   · `pmdg-aircraft-738` and `pmdg-tablet-73x` → both "737-800"
 *     (the second is PMDG's EFB/tablet, not the aircraft).
 *   · Loose liveries generically titled "Liveries".
 * For those groups we derive a distinctive suffix from the folder name:
 * we remove the tokens common to the whole group (vendor, etc.) and
 * show the rest prettified: "737-800 (Tablet 73x)".
 *
 * Returns a Map folder → displayTitle ONLY for the ones that need a
 * suffix; the rest use their title as is.
 */
export function disambiguateTitles(
  items: { folderName: string; title: string }[],
): Map<string, string> {
  const out = new Map<string, string>();
  const groups = new Map<string, { folderName: string; title: string }[]>();
  for (const it of items) {
    const key = it.title.trim().toLowerCase();
    const arr = groups.get(key) ?? [];
    arr.push(it);
    groups.set(key, arr);
  }
  for (const members of groups.values()) {
    if (members.length < 2) continue;
    // Tokens common to ALL the folders in the group (lowercase) —
    // typically the vendor ("pmdg") — add no distinction.
    const tokenSets = members.map(
      (m) =>
        new Set(
          m.folderName
            .toLowerCase()
            .split(/[-_\s]+/)
            .filter(Boolean),
        ),
    );
    const common = new Set(
      [...tokenSets[0]].filter((t) => tokenSets.every((s) => s.has(t))),
    );
    for (const m of members) {
      const distinct = m.folderName
        .split(/[-_\s]+/)
        .filter((t) => t && !common.has(t.toLowerCase()))
        .join(" ");
      const suffix = prettify(distinct || m.folderName, 26);
      out.set(m.folderName, `${m.title} (${suffix})`);
    }
  }
  return out;
}

function prettify(s: string, maxLen: number): string {
  const pretty = s
    .split(/\s+/)
    .map((w) =>
      // Short codes like "73x"/"738" in uppercase; normal
      // words with an initial capital.
      w.length <= 4 ? w.toUpperCase() : w.charAt(0).toUpperCase() + w.slice(1),
    )
    .join(" ");
  return pretty.length > maxLen ? `${pretty.slice(0, maxLen - 1)}…` : pretty;
}
