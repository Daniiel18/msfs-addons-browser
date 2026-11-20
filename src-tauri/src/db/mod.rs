use std::path::Path;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{ConnectOptions, SqlitePool};

pub async fn init(app_data_dir: &Path) -> anyhow::Result<SqlitePool> {
    let db_path = app_data_dir.join("msfs-addons.db");
    tracing::info!("opening database at {}", db_path.display());

    let opts = SqliteConnectOptions::new()
        .filename(&db_path)
        .create_if_missing(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .foreign_keys(true)
        .log_statements(tracing::log::LevelFilter::Debug);

    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(opts)
        .await
        .map_err(|e| {
            tracing::error!("db: pool connect_with failed: {e:#}");
            e
        })?;
    tracing::info!("db: pool connected, running migrations…");

    // Applied migrations whose checksum changed only with the line endings
    // (Git's autocrlf, v3.7.1: "migration 1 was previously applied but has
    // been modified" left the splash blank) get the current checksum before
    // `migrate!` checks them. See `normalize_migration_checksums`.
    if let Err(e) = normalize_migration_checksums(&pool).await {
        tracing::warn!(
            "db: normalize_migration_checksums failed (no-op if table does not exist yet): {e:#}"
        );
    }

    // (v6.2.24) Automatic BACKUP of the DB before applying NEW
    // migrations. The flight history is valuable (hundreds of thousands of
    // track points); if a migration went wrong, `msfs-addons.db.bak` allows
    // recovery. It is only copied when there really are pending migrations
    // (not on every startup) and after a WAL checkpoint so the copy
    // is consistent. A single rotating .bak (the last upgrade's).
    let migrator = sqlx::migrate!("./migrations");
    let applied: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
        .fetch_one(&pool)
        .await
        .unwrap_or(0);
    let total = migrator.iter().count() as i64;
    if applied > 0 && applied < total {
        let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&pool)
            .await;
        let backup = db_path.with_extension("db.bak");
        match std::fs::copy(&db_path, &backup) {
            Ok(bytes) => tracing::info!(
                "db: pre-migration backup written ({:.1} MB) at {} — {} new migrations to apply",
                bytes as f64 / 1_048_576.0,
                backup.display(),
                total - applied
            ),
            Err(e) => tracing::warn!("db: pre-migration backup failed (continuing): {e:#}"),
        }
    }

    // (v3.7.1) Migration with explicit logging in case it fails — without
    // this a failure propagated silently (the `?` kills Tauri's setup
    // without us seeing what happened).
    match migrator.run(&pool).await {
        Ok(()) => tracing::info!("db: migrations applied OK"),
        Err(e) => {
            // The interface has not sent its language yet: both languages.
            use crate::i18n::{tr_in, Lang};
            let error = format!("{e:#}");
            let path = db_path.display().to_string();
            let text = |lang| tr_in(lang, "db.migrateFailed").replace("{e}", &error).replace("{path}", &path);
            let msg = format!("{}\n\n— — —\n\n{}", text(Lang::Es), text(Lang::En));
            let title = format!("SimFleet — {} / {}", tr_in(Lang::Es, "db.errorTitle"), tr_in(Lang::En, "db.errorTitle"));
            tracing::error!("db: sqlx migrate FAILED: {e:#}");
            #[cfg(windows)]
            {
                use std::os::windows::ffi::OsStrExt;
                let wide_msg: Vec<u16> = std::ffi::OsStr::new(&msg)
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                let wide_title: Vec<u16> = std::ffi::OsStr::new(&title)
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
                        None,
                        windows::core::PCWSTR(wide_msg.as_ptr()),
                        windows::core::PCWSTR(wide_title.as_ptr()),
                        windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
                    );
                }
            }
            return Err(e.into());
        }
    }

    // (v4.0.2) Automatic maintenance at startup — safe window
    // (the watcher is not writing yet). NON-destructive: diagnostics + frees
    // the WAL (which reached hundreds of MB and made every connection slow) +
    // configures auto-checkpoint so it does not bloat again.
    run_db_maintenance(&pool).await;

    // (v3.24.0) After the massive track point dedup (migration 033) the
    // DB is left with many free pages. We reclaim them with VACUUM —
    // which CANNOT run inside a transaction, which is why it goes here
    // (outside the sqlx migration) and not inside the .sql.
    if let Err(e) = vacuum_if_bloated(&pool).await {
        tracing::warn!("db: vacuum_if_bloated failed (non-fatal): {e:#}");
    }

    Ok(pool)
}

/// (v4.0.2) Automatic database maintenance at startup.
///
/// It runs in `init()`, BEFORE the SimConnect watcher starts
/// writing — a safe window with no concurrent writers. It is **non-
/// destructive**: it does not delete a single flight or track point of the user.
///
///   1. **Diagnostics**: real DB size, free space, rows per
///      table and top flights by number of track points. This reveals WHAT is
///      bloating the DB (typically very dense VAS-ACARS imports) so that
///      a PRECISE and safe pruning can be designed later.
///   2. **WAL checkpoint (TRUNCATE)**: dumps the `.db-wal` into the main
///      file and truncates it to 0. The user had a ~211 MB WAL that
///      made each pool connection take >2 s to acquire
///      (`slow_acquire` warnings). This also reduces disk contention
///      with MSFS (which streams scenery from the same disk).
///   3. **wal_autocheckpoint**: keeps the WAL small (~4 MB) from here
///      on so it does not bloat again.
///   4. **optimize**: refreshes index statistics.
async fn run_db_maintenance(pool: &SqlitePool) {
    if let Err(e) = log_db_diagnostics(pool).await {
        tracing::warn!("db: diagnostics failed (non-fatal): {e:#}");
    }
    match sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(pool)
        .await
    {
        Ok(_) => tracing::info!("db: WAL checkpoint(TRUNCATE) OK — WAL liberado"),
        Err(e) => tracing::warn!("db: WAL checkpoint failed (non-fatal): {e:#}"),
    }
    // ~1000 pages × 4 KB ≈ 4 MB of WAL max before auto-checkpoint.
    let _ = sqlx::query("PRAGMA wal_autocheckpoint = 1000")
        .execute(pool)
        .await;
    let _ = sqlx::query("PRAGMA optimize").execute(pool).await;
}

/// (v4.0.2) Logs DB size metrics and per-table counts.
/// Meant so that, looking at `simfleet.log`, we know exactly which
/// table/flight is bloating the database — without guessing or deleting blindly.
async fn log_db_diagnostics(pool: &SqlitePool) -> anyhow::Result<()> {
    let page_count: i64 = sqlx::query_scalar("PRAGMA page_count")
        .fetch_one(pool)
        .await
        .unwrap_or(0);
    let page_size: i64 = sqlx::query_scalar("PRAGMA page_size")
        .fetch_one(pool)
        .await
        .unwrap_or(0);
    let freelist: i64 = sqlx::query_scalar("PRAGMA freelist_count")
        .fetch_one(pool)
        .await
        .unwrap_or(0);
    tracing::info!(
        "db diag: size={:.1} MB (page_count={}, page_size={}) · free={:.1} MB ({} pages)",
        (page_count * page_size) as f64 / 1_048_576.0,
        page_count,
        page_size,
        (freelist * page_size) as f64 / 1_048_576.0,
        freelist,
    );
    for table in [
        "flight_log",
        "flight_log_track",
        "flight_log_phase",
        "score_item",
        "addons",
        "community_packages",
    ] {
        let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(pool)
            .await
            .unwrap_or(-1);
        tracing::info!("db diag: {} → {} rows", table, n);
    }
    let top: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT flight_id, COUNT(*) c FROM flight_log_track GROUP BY flight_id ORDER BY c DESC LIMIT 5",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    for (fid, c) in top {
        tracing::info!("db diag: flight {} → {} track points", fid, c);
    }
    // Sample of timestamps — needed to know the exact format
    // BEFORE any time-based pruning (avoids deleting what should not be).
    let sample: Vec<(String,)> =
        sqlx::query_as("SELECT ts FROM flight_log_track ORDER BY id DESC LIMIT 3")
            .fetch_all(pool)
            .await
            .unwrap_or_default();
    for (ts,) in sample {
        tracing::info!("db diag: muestra ts='{}'", ts);
    }
    Ok(())
}

/// (v3.24.0) Runs `VACUUM` only once if the file has a lot of
/// free space (typical after the massive dedup of migration 033 that
/// deleted the duplicate track points). It only fires with a large
/// freelist (~40 MB); after compacting, the freelist drops and it does not repeat on
/// later startups, so it does not penalize normal startup.
async fn vacuum_if_bloated(pool: &SqlitePool) -> anyhow::Result<()> {
    let freelist: i64 = sqlx::query_scalar("PRAGMA freelist_count")
        .fetch_one(pool)
        .await
        .unwrap_or(0);
    const THRESHOLD_PAGES: i64 = 10_000; // ~40 MB with 4 KB pages
    if freelist > THRESHOLD_PAGES {
        tracing::info!(
            "db: {} free pages (> {}) → VACUUM to reclaim disk",
            freelist,
            THRESHOLD_PAGES
        );
        sqlx::query("VACUUM").execute(pool).await?;
        tracing::info!("db: VACUUM completed");
    }
    Ok(())
}

/// Brings the stored checksums of applied migrations in line with this
/// build, so `migrate!` does not refuse to start over them.
///
/// A migration whose text differs only in line endings (Git's autocrlf turns
/// LF into CRLF when the files move between checkouts) is the same migration:
/// its checksum is updated quietly. Any other difference means a released
/// migration was edited. Its new text never runs on databases that already
/// applied it, so that is logged as an error; the checksum is still updated
/// so the app keeps starting. `released_migrations_keep_their_text` stops
/// such an edit before a release.
///
/// A fresh install has no `_sqlx_migrations` yet: nothing to do.
async fn normalize_migration_checksums(pool: &SqlitePool) -> anyhow::Result<()> {
    let table_exists: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type='table' AND name='_sqlx_migrations'",
    )
    .fetch_optional(pool)
    .await?;
    if table_exists.is_none() {
        tracing::debug!("db: no _sqlx_migrations yet (first run)");
        return Ok(());
    }

    let migrator = sqlx::migrate!("./migrations");
    let mut updated = 0;
    for migration in migrator.iter() {
        let version = migration.version;
        let new_checksum: &[u8] = &migration.checksum;
        let stored: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT checksum FROM _sqlx_migrations WHERE version = ?1",
        )
        .bind(version)
        .fetch_optional(pool)
        .await?;
        let Some(stored) = stored else { continue };
        if stored.as_slice() == new_checksum {
            continue;
        }
        if line_endings_only(&migration.sql, &stored) {
            tracing::info!(
                "db: migration {} ({}) differs only in line endings; checksum updated",
                version,
                migration.description
            );
        } else {
            tracing::error!(
                "db: migration {} ({}) was edited after it was applied; its new text does not run here. Checksum updated so the app starts",
                version,
                migration.description
            );
        }
        sqlx::query("UPDATE _sqlx_migrations SET checksum = ?1 WHERE version = ?2")
            .bind(new_checksum)
            .bind(version)
            .execute(pool)
            .await?;
        updated += 1;
    }
    if updated > 0 {
        tracing::info!("db: {updated} migration checksum(s) updated");
    }
    Ok(())
}

/// Whether `stored` is the checksum (SHA-384, as sqlx computes it) of `sql`
/// written with LF or with CRLF line endings.
fn line_endings_only(sql: &str, stored: &[u8]) -> bool {
    use sha2::{Digest, Sha384};
    let lf = sql.replace("\r\n", "\n");
    let crlf = lf.replace('\n', "\r\n");
    [lf, crlf].iter().any(|text| Sha384::digest(text.as_bytes()).as_slice() == stored)
}

pub mod repo {
    use sqlx::SqlitePool;

    use crate::download::DownloadJob;
    use crate::sources::Addon;

    pub async fn upsert_addon(pool: &SqlitePool, addon: &Addon) -> anyhow::Result<()> {
        // `released_at` is updated with `COALESCE(?, released_at)` —
        // if the scraper did not extract a date this time, we keep the
        // previous one. Some old posts lose the `<time>` when
        // the theme changes.
        sqlx::query(
            r#"
            INSERT INTO addons (id, source, title, developer, name, version, icao, simulator, page_url, released_at, image_url)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                developer = excluded.developer,
                name = excluded.name,
                version = excluded.version,
                icao = excluded.icao,
                simulator = excluded.simulator,
                page_url = excluded.page_url,
                -- (02/11) When the version changed (the values on the right
                -- are the ones from before this UPDATE).
                version_seen_at = CASE WHEN addons.version IS NOT excluded.version
                                       THEN datetime('now') ELSE addons.version_seen_at END,
                released_at = COALESCE(excluded.released_at, addons.released_at),
                image_url = COALESCE(excluded.image_url, addons.image_url),
                last_seen_at = datetime('now')
            "#,
        )
        .bind(&addon.id)
        .bind(&addon.source)
        .bind(&addon.title)
        .bind(&addon.developer)
        .bind(&addon.name)
        .bind(&addon.version)
        .bind(&addon.icao)
        .bind(&addon.simulator)
        .bind(&addon.page_url)
        .bind(&addon.released_at)
        .bind(&addon.image_url)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// (v5.0.0) Returns `(page_url, icao)` of the catalog addon by its
    /// id — so the download can fetch the "Optional
    /// Configuration" note from its page on install.
    pub async fn get_addon_page(
        pool: &SqlitePool,
        addon_id: &str,
    ) -> anyhow::Result<Option<(String, Option<String>)>> {
        let row: Option<(String, Option<String>)> =
            sqlx::query_as("SELECT page_url, icao FROM addons WHERE id = ?1")
                .bind(addon_id)
                .fetch_optional(pool)
                .await?;
        Ok(row.filter(|(url, _)| !url.is_empty()))
    }

    /// (25/10) `(source, name, icao)` of a catalog addon: what to use to
    /// search for it again in its source to open its card.
    pub async fn addon_lookup(
        pool: &SqlitePool,
        addon_id: &str,
    ) -> anyhow::Result<Option<(String, String, Option<String>)>> {
        Ok(sqlx::query_as("SELECT source, name, icao FROM addons WHERE id = ?1")
            .bind(addon_id)
            .fetch_optional(pool)
            .await?)
    }

    /// Context needed to register an installation in the DB. The optional
    /// fields are used when we have a source addon
    /// (torrent download from a known source); for a manual
    /// installation `title` + `install_path` + `size` is enough.
    #[derive(Debug, Clone)]
    pub struct InstallRecord {
        pub id: String,
        pub addon_id: Option<String>,
        pub source: Option<String>,
        pub title: String,
        pub name: Option<String>,
        pub developer: Option<String>,
        pub version: Option<String>,
        pub install_path: String,
        pub size_bytes: Option<i64>,
    }

    /// Inserts a new row into `installed_addons`. It does no upsert: each
    /// installation is an independent event, even if it overwrites a
    /// previous one of the same addon — that lets us see the full history.
    pub async fn record_install(pool: &SqlitePool, rec: &InstallRecord) -> anyhow::Result<()> {
        sqlx::query(
            r#"
            INSERT INTO installed_addons (
                id, addon_id, source, title, name, developer, version,
                install_path, size_bytes
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            "#,
        )
        .bind(&rec.id)
        .bind(&rec.addon_id)
        .bind(&rec.source)
        .bind(&rec.title)
        .bind(&rec.name)
        .bind(&rec.developer)
        .bind(&rec.version)
        .bind(&rec.install_path)
        .bind(&rec.size_bytes)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Deletes a row from the history. It does not touch the disk — the physical
    /// deletion of the folder in Community is a separate step (and for
    /// now optional, confirmed by the user).
    pub async fn forget_install(pool: &SqlitePool, id: &str) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM installed_addons WHERE id = ?1")
            .bind(id)
            .execute(pool)
            .await?;
        Ok(())
    }

    /// Enriched row that travels to the frontend. The additional fields
    /// (vs the old definition) are those denormalized in migration
    /// 002 so that manual installations — without a row in `addons` —
    /// can also be displayed without a JOIN.
    #[derive(Debug, serde::Serialize, sqlx::FromRow)]
    #[serde(rename_all = "camelCase")]
    pub struct InstalledAddonRow {
        pub id: String,
        pub addon_id: Option<String>,
        pub source: Option<String>,
        pub title: String,
        pub name: Option<String>,
        pub developer: Option<String>,
        pub version: Option<String>,
        pub install_path: String,
        pub size_bytes: Option<i64>,
        pub installed_at: String,
    }

    pub async fn list_installed(pool: &SqlitePool) -> anyhow::Result<Vec<InstalledAddonRow>> {
        let rows = sqlx::query_as::<_, InstalledAddonRow>(
            r#"
            SELECT id, addon_id, source, title, name, developer, version,
                   install_path, size_bytes, installed_at
            FROM installed_addons
            ORDER BY installed_at DESC
            "#,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    /// Raw row of the GSX cache. We return the JSON unparsed
    /// because deserialization lives in `gsx::cache_get` — so the
    /// repo does not depend on the scraper's concrete struct.
    #[derive(Debug, sqlx::FromRow)]
    pub struct GsxCacheRow {
        pub profiles_json: String,
        pub fetched_at: String,
    }

    pub async fn get_gsx_lookup(
        pool: &SqlitePool,
        icao: &str,
    ) -> anyhow::Result<Option<GsxCacheRow>> {
        let row = sqlx::query_as::<_, GsxCacheRow>(
            r#"SELECT profiles_json, fetched_at FROM gsx_lookups WHERE icao = ?1"#,
        )
        .bind(icao)
        .fetch_optional(pool)
        .await?;
        Ok(row)
    }

    /// Inserts or replaces the cache entry for `icao`. The payload
    /// must be a serialized JSON of `Vec<GsxProfile>` — empty counts
    /// as a negative cache so as not to retry against flightsim.to.
    pub async fn set_gsx_lookup(
        pool: &SqlitePool,
        icao: &str,
        profiles_json: &str,
    ) -> anyhow::Result<()> {
        sqlx::query(
            r#"
            INSERT INTO gsx_lookups (icao, profiles_json, fetched_at)
            VALUES (?1, ?2, datetime('now'))
            ON CONFLICT(icao) DO UPDATE SET
                profiles_json = excluded.profiles_json,
                fetched_at = excluded.fetched_at
            "#,
        )
        .bind(icao)
        .bind(profiles_json)
        .execute(pool)
        .await?;
        Ok(())
    }

    // -----------------------------------------------------------------
    // Community packages
    // -----------------------------------------------------------------

    /// Enriched row with resolved coordinates (when the package's
    /// ICAO exists in `airports`). It is what the map draws.
    /// We use Option for lat/lon because there are legitimate packages without a
    /// known ICAO (livery packs, sound packs) — they still appear
    /// in the side list but not on the map.
    #[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
    #[serde(rename_all = "camelCase")]
    pub struct CommunityPackageRow {
        pub folder_name: String,
        pub install_path: String,
        pub title: String,
        pub creator: Option<String>,
        pub content_type: Option<String>,
        pub package_version: Option<String>,
        pub minimum_game_version: Option<String>,
        pub icao: Option<String>,
        pub size_bytes: Option<i64>,
        pub folder_modified_at: Option<String>,
        pub dependencies_count: i64,
        pub scanned_at: String,
        /// (v4.25.0) State of the package in the sim. `false` = the toggle
        /// renamed layout.json → layout.json.disabled and MSFS
        /// ignores it. The scanner recalculates it from the FS on every scan.
        pub enabled: bool,
        /// (v4.28.0) The package's own SimObjects/Airplanes
        /// containers (JSON-encoded). The frontend needs them to
        /// tell a real aircraft (with its own containers) from
        /// a livery (without containers or with an external base_container).
        #[sqlx(default)]
        pub simobject_dirs_json: String,
        /// (v4.28.0) `base_container` values from aircraft.cfg
        /// (last path component, JSON-encoded).
        #[sqlx(default)]
        pub base_containers_json: String,
        /// (v4.31.0) true if it has its own 3D geometry (real aircraft vs
        /// texture/cockpit modification). ⚠️ Unreliable for classifying:
        /// false on encrypted aircraft, true on cockpit mods.
        pub has_own_model: bool,
        /// (v7.2.2) true if any container carries its flight model
        /// (flight_model.cfg / .air). DEFINITIVE aircraft signal — it holds for
        /// encrypted ones (PMDG/Fenix/iniBuilds) and excludes liveries/mods.
        #[sqlx(default)]
        pub has_flight_model: bool,
        /// (v4.31.0) false if the package has no manifest.json (3rd-party).
        pub has_manifest: bool,
        /// (03/11) ICAO types declared by the `aircraft.cfg` (JSON).
        pub icao_types_json: String,
        /// (04/11) Real last update of the addon.
        pub last_update: Option<String>,
        /// (04/11) User's stars (1-5).
        pub rating: Option<i64>,
        /// (05/11) Real folder, if in Community it is a link.
        #[sqlx(default)]
        pub link_target: Option<String>,
        /// (05/11) That real folder belongs to an installer.
        #[sqlx(default)]
        pub link_managed: bool,
        /// (05/11) Where else this package is (`Community2024`).
        #[sqlx(default)]
        pub also_in: Option<String>,
        /// (06/11) Type given by the user. It rules over the detected one.
        #[sqlx(default)]
        pub user_type: Option<String>,
        /// (06/11) User's labels (JSON).
        #[sqlx(default)]
        pub user_tags_json: Option<String>,
        /// (v4.29.0) Absolute path of the thumbnail resolved during the
        /// scan (`<pkg>/thumbnail.jpg`, `SimObjects/Airplanes/*/…`, or the
        /// `layout.json` fallback). NULL → the frontend draws the premium
        /// silhouette. `package_thumbnail` reads this path: O(1) at runtime.
        #[sqlx(default)]
        pub thumbnail_path: Option<String>,
        pub airport_name: Option<String>,
        pub latitude: Option<f64>,
        pub longitude: Option<f64>,
        /// (v4.24.1) Computed in Rust (not a column): true if the
        /// package looks like a library/complement (AIRAC, night lights,
        /// enhancements, excludes…). The map uses it to NOT draw it and
        /// the dashboard to not count it — same logic for both.
        #[sqlx(default)]
        pub is_library_pack: bool,
    }

    pub async fn list_community_packages(
        pool: &SqlitePool,
    ) -> anyhow::Result<Vec<CommunityPackageRow>> {
        let rows = sqlx::query_as::<_, CommunityPackageRow>(
            r#"
            SELECT cp.folder_name,
                   cp.install_path,
                   cp.title,
                   cp.creator,
                   cp.content_type,
                   cp.package_version,
                   cp.minimum_game_version,
                   cp.icao,
                   cp.size_bytes,
                   cp.folder_modified_at,
                   cp.dependencies_count,
                   cp.scanned_at,
                   cp.enabled,
                   cp.simobject_dirs_json,
                   cp.base_containers_json,
                   cp.thumbnail_path,
                   cp.has_own_model,
                   cp.has_flight_model,
                   cp.has_manifest,
                   cp.icao_types_json,
                   cp.last_update,
                   cp.link_target,
                   cp.link_managed,
                   cp.also_in,
                   r.stars      AS rating,
                   m.user_type  AS user_type,
                   m.tags       AS user_tags_json,
                   ap.name      AS airport_name,
                   ap.latitude  AS latitude,
                   ap.longitude AS longitude
            FROM community_packages cp
            LEFT JOIN airports ap ON ap.icao = UPPER(cp.icao)
            LEFT JOIN addon_rating r ON r.folder_name = cp.folder_name
            LEFT JOIN addon_user_meta m ON m.folder_name = cp.folder_name
            ORDER BY cp.title COLLATE NOCASE ASC
            "#,
        )
        .fetch_all(pool)
        .await?;
        // (v4.24.1) Library/complement classification computed here —
        // single source of truth shared with the dashboard.
        let mut rows = rows;
        for r in &mut rows {
            r.is_library_pack =
                crate::community_scanner::is_library_pack(&r.title, &r.folder_name);
        }
        Ok(rows)
    }

    /// (04/11) Saves or, without stars, removes an addon's rating.
    pub async fn set_addon_rating(pool: &SqlitePool, folder: &str, stars: Option<i64>) -> anyhow::Result<()> {
        match stars {
            Some(n) if !(1..=5).contains(&n) => anyhow::bail!("rating out of range: {n}"),
            Some(n) => {
                sqlx::query(
                    r#"INSERT INTO addon_rating (folder_name, stars) VALUES (?1, ?2)
                       ON CONFLICT(folder_name) DO UPDATE SET
                           stars = excluded.stars, updated_at = datetime('now')"#,
                )
                .bind(folder)
                .bind(n)
                .execute(pool)
                .await?;
            }
            None => {
                sqlx::query("DELETE FROM addon_rating WHERE folder_name = ?1")
                    .bind(folder)
                    .execute(pool)
                    .await?;
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------
    // (v4.25.0) Link Map — edges and positions of the addon graph
    // -----------------------------------------------------------------

    /// Directed edge of the dependency graph: `source` (base
    /// package, e.g. the aircraft) → `target` (dependent: livery,
    /// soundpack, tweak). `origin` = 'auto' (seeded from the manifest)
    /// or 'manual' (created by the user in the Link Map).
    #[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
    #[serde(rename_all = "camelCase")]
    pub struct AddonLinkRow {
        pub id: i64,
        pub source_folder: String,
        pub target_folder: String,
        pub origin: String,
        #[serde(skip)]
        pub conditions_json: Option<String>,
        /// (05/11) The link only applies on certain flights.
        #[sqlx(skip)]
        pub conditions: Option<crate::link_conditions::LinkConditions>,
    }

    pub async fn list_addon_links(pool: &SqlitePool) -> anyhow::Result<Vec<AddonLinkRow>> {
        let mut rows = sqlx::query_as::<_, AddonLinkRow>(
            "SELECT id, source_folder, target_folder, origin, conditions_json FROM addon_links WHERE origin != 'auto_removed' ORDER BY id",
        )
        .fetch_all(pool)
        .await?;
        for row in &mut rows {
            row.conditions = row.conditions_json.as_deref().and_then(|json| serde_json::from_str(json).ok());
        }
        Ok(rows)
    }

    /// (05/11) Sets or removes the condition of a manual link. `false` if there is no
    /// such manual link: automatic ones carry no condition.
    pub async fn set_addon_link_conditions(
        pool: &SqlitePool,
        source_folder: &str,
        target_folder: &str,
        conditions: Option<&crate::link_conditions::LinkConditions>,
    ) -> anyhow::Result<bool> {
        let json = conditions.map(serde_json::to_string).transpose()?;
        let done = sqlx::query(
            r#"
            UPDATE addon_links SET conditions_json = ?3
            WHERE source_folder = ?1 AND target_folder = ?2 AND origin = 'manual'
            "#,
        )
        .bind(source_folder)
        .bind(target_folder)
        .bind(json)
        .execute(pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn add_addon_link(
        pool: &SqlitePool,
        source_folder: &str,
        target_folder: &str,
    ) -> anyhow::Result<()> {
        sqlx::query(
            r#"
            INSERT OR IGNORE INTO addon_links (source_folder, target_folder, origin)
            VALUES (?1, ?2, 'manual')
            "#,
        )
        .bind(source_folder)
        .bind(target_folder)
        .execute(pool)
        .await?;
        Ok(())
    }

    pub async fn remove_addon_link(
        pool: &SqlitePool,
        source_folder: &str,
        target_folder: &str,
    ) -> anyhow::Result<()> {
        let changed = sqlx::query(
            "UPDATE addon_links SET origin = 'auto_removed' WHERE source_folder = ?1 AND target_folder = ?2 AND origin = 'auto'",
        )
        .bind(source_folder)
        .bind(target_folder)
        .execute(pool)
        .await?
        .rows_affected();
        if changed == 0 {
            sqlx::query(
                "DELETE FROM addon_links WHERE source_folder = ?1 AND target_folder = ?2",
            )
            .bind(source_folder)
            .bind(target_folder)
            .execute(pool)
            .await?;
        }
        Ok(())
    }

    /// Persisted position of a node on the Link Map canvas.
    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize, sqlx::FromRow)]
    #[serde(rename_all = "camelCase")]
    pub struct AddonNodePosition {
        pub folder_name: String,
        pub x: f64,
        pub y: f64,
    }

    pub async fn list_addon_node_positions(
        pool: &SqlitePool,
    ) -> anyhow::Result<Vec<AddonNodePosition>> {
        let rows = sqlx::query_as::<_, AddonNodePosition>(
            "SELECT folder_name, x, y FROM addon_link_positions",
        )
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    pub async fn save_addon_node_positions(
        pool: &SqlitePool,
        positions: &[AddonNodePosition],
    ) -> anyhow::Result<()> {
        let mut tx = pool.begin().await?;
        for p in positions {
            sqlx::query(
                r#"
                INSERT INTO addon_link_positions (folder_name, x, y)
                VALUES (?1, ?2, ?3)
                ON CONFLICT(folder_name) DO UPDATE SET x = excluded.x, y = excluded.y
                "#,
            )
            .bind(&p.folder_name)
            .bind(p.x)
            .bind(p.y)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Returns the unique ICAOs detected in Community that have a
    /// `package_version`. It is the list the update detector
    /// uses to go and query the sources.
    pub async fn community_icaos_with_version(
        pool: &SqlitePool,
    ) -> anyhow::Result<Vec<String>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            r#"
            SELECT DISTINCT UPPER(icao) FROM community_packages
            WHERE icao IS NOT NULL AND icao <> ''
              AND package_version IS NOT NULL AND package_version <> ''
              AND UPPER(content_type) = 'SCENERY'
            "#,
        )
        .fetch_all(pool)
        .await?;
        Ok(rows.into_iter().map(|(s,)| s).collect())
    }

    /// Extra search terms to refresh updates for
    /// AIRCRAFT/INSTRUMENT/MISC. Since those have no ICAO, we use
    /// the first distinctive word of the title — enough for
    /// the Simplaza/SceneryAddons scraper to return the right addon
    /// when it exists.
    pub async fn community_addon_keywords_with_version(
        pool: &SqlitePool,
    ) -> anyhow::Result<Vec<String>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            r#"
            SELECT DISTINCT title FROM community_packages
            WHERE package_version IS NOT NULL AND package_version <> ''
              AND UPPER(content_type) IN ('AIRCRAFT', 'INSTRUMENT', 'MISC')
            "#,
        )
        .fetch_all(pool)
        .await?;
        let mut keywords: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for (title,) in rows {
            for word in title.split_whitespace() {
                let trimmed = word
                    .trim_matches(|c: char| !c.is_alphanumeric())
                    .to_string();
                if trimmed.len() >= 4 && trimmed.chars().any(|c| c.is_alphabetic()) {
                    keywords.insert(trimmed);
                    break;
                }
            }
        }
        Ok(keywords.into_iter().collect())
    }

    /// A detected update: the local package + the best version
    /// in the catalog (`addons.version`) for the same ICAO.
    /// We do the version comparison in Rust (not SQL) because
    /// SQLite does not understand semver.
    #[derive(Debug, Clone, sqlx::FromRow)]
    pub struct UpdateCandidate {
        pub folder_name: String,
        pub title: String,
        pub icao: String,
        pub installed_version: String,
        pub catalog_version: String,
        pub catalog_source: String,
        pub catalog_addon_id: String,
        pub catalog_page_url: String,
        /// (v4.16.3) Manifest creator + catalog developer — the
        /// creator↔developer match is NOW done in Rust (`compute_available`)
        /// normalizing to alphanumerics only, robust against Unicode dashes
        /// (the catalog's en-dash "–" vs the manifest's ASCII "-", etc.).
        #[sqlx(default)]
        pub creator: String,
        #[sqlx(default)]
        pub developer: String,
        /// (25/10) Addon name and image in the catalog: tie-breaker between
        /// variants (777-200ER/LR) and the updates modal's card.
        #[sqlx(default)]
        pub catalog_name: String,
        #[sqlx(default)]
        pub catalog_image_url: Option<String>,
    }

    // -----------------------------------------------------------------
    // Cache de update checks
    // -----------------------------------------------------------------

    #[derive(Debug, Clone, sqlx::FromRow)]
    pub struct UpdateCheckCacheRow {
        pub icao: String,
        pub source: String,
        pub last_known_version: Option<String>,
        pub catalog_addon_id: Option<String>,
        pub checked_at: String,
    }

    pub async fn get_update_check_cache(
        pool: &SqlitePool,
        icao: &str,
        source: &str,
    ) -> anyhow::Result<Option<UpdateCheckCacheRow>> {
        let row = sqlx::query_as::<_, UpdateCheckCacheRow>(
            r#"
            SELECT icao, source, last_known_version, catalog_addon_id, checked_at
            FROM update_check_cache
            WHERE icao = ?1 AND source = ?2
            "#,
        )
        .bind(icao)
        .bind(source)
        .fetch_optional(pool)
        .await?;
        Ok(row)
    }

    pub async fn set_update_check_cache(
        pool: &SqlitePool,
        icao: &str,
        source: &str,
        last_known_version: Option<&str>,
        catalog_addon_id: Option<&str>,
    ) -> anyhow::Result<()> {
        sqlx::query(
            r#"
            INSERT INTO update_check_cache (icao, source, last_known_version, catalog_addon_id, checked_at)
            VALUES (?1, ?2, ?3, ?4, datetime('now'))
            ON CONFLICT(icao, source) DO UPDATE SET
                last_known_version = excluded.last_known_version,
                catalog_addon_id   = excluded.catalog_addon_id,
                checked_at         = excluded.checked_at
            "#,
        )
        .bind(icao)
        .bind(source)
        .bind(last_known_version)
        .bind(catalog_addon_id)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Returns **all** catalog ↔ community matches by ICAO.
    /// The same `folder_name` can appear N times (one for each
    /// addon in the catalog with that ICAO). The caller (`updates.rs`)
    /// groups by folder and keeps the one with the **highest version** —
    /// not the most recent, which is what gave wrong
    /// notifications (the last source searched won even with a
    /// lower version).
    // -----------------------------------------------------------------
    // Updates dismissed by the user ("mark as seen")
    // -----------------------------------------------------------------

    /// Inserts or replaces an entry — an update stays hidden
    /// until the user presses "Reload", installs it, or a
    /// NEWER VERSION than the dismissed one comes out (v6.2.22: the dismissal stores
    /// the catalog's version; dismissing v1.0.2 does not silence v1.0.3).
    pub async fn dismiss_update(
        pool: &SqlitePool,
        folder_name: &str,
        latest_version: &str,
    ) -> anyhow::Result<()> {
        sqlx::query(
            r#"
            INSERT INTO dismissed_updates (folder_name, latest_version, dismissed_at)
            VALUES (?1, ?2, datetime('now'))
            ON CONFLICT(folder_name) DO UPDATE
                SET dismissed_at = excluded.dismissed_at,
                    latest_version = excluded.latest_version
            "#,
        )
        .bind(folder_name)
        .bind(latest_version)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Clears all the dismissed ones — the notifications panel
    /// calls this before each manual refresh so that
    /// pending ones always show up again.
    pub async fn clear_dismissed_updates(pool: &SqlitePool) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM dismissed_updates")
            .execute(pool)
            .await?;
        Ok(())
    }

    /// Returns folder_name → dismissed version. We load it once
    /// in `compute_available` and filter in memory — cheaper
    /// than a JOIN when there are only dozens of rows.
    pub async fn list_dismissed_versions(
        pool: &SqlitePool,
    ) -> anyhow::Result<std::collections::HashMap<String, String>> {
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT folder_name, latest_version FROM dismissed_updates")
                .fetch_all(pool)
                .await?;
        Ok(rows.into_iter().collect())
    }

    // -----------------------------------------------------------------
    // (02/11) Catalog version that SimFleet installed in each folder
    // -----------------------------------------------------------------

    /// Catalog version of an addon at this moment.
    pub async fn addon_version(pool: &SqlitePool, addon_id: &str) -> Option<String> {
        sqlx::query_scalar::<_, Option<String>>("SELECT version FROM addons WHERE id = ?1")
            .bind(addon_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
            .flatten()
            .filter(|v| !v.trim().is_empty())
    }

    /// Records that SimFleet installed `version` of that catalog addon in that
    /// Community folder (the last installation rules).
    pub async fn record_catalog_install(
        pool: &SqlitePool,
        folder_name: &str,
        addon_id: &str,
        source: Option<&str>,
        version: &str,
    ) -> anyhow::Result<()> {
        sqlx::query(
            r#"
            INSERT INTO catalog_installs (folder_name, addon_id, source, version, installed_at)
            VALUES (?1, ?2, ?3, ?4, datetime('now'))
            ON CONFLICT(folder_name, addon_id) DO UPDATE SET
                source = excluded.source,
                version = excluded.version,
                installed_at = excluded.installed_at
            "#,
        )
        .bind(folder_name)
        .bind(addon_id)
        .bind(source)
        .bind(version)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// (lowercase folder, addon) → installed catalog version.
    pub async fn catalog_installs(
        pool: &SqlitePool,
    ) -> anyhow::Result<std::collections::HashMap<(String, String), String>> {
        let rows: Vec<(String, String, String)> =
            sqlx::query_as("SELECT folder_name, addon_id, version FROM catalog_installs")
                .fetch_all(pool)
                .await?;
        Ok(rows
            .into_iter()
            .map(|(folder, addon, version)| ((folder.to_lowercase(), addon), version))
            .collect())
    }

    // -----------------------------------------------------------------
    // Update diagnostics
    // -----------------------------------------------------------------

    /// Structured snapshot of the whole update detection
    /// chain for a specific package. A Tauri command exposes it
    /// so the UI can show exactly which link is
    /// failing — without asking the user to look at logs or edit
    /// SQL by hand.
    #[derive(Debug, Clone, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct UpdateDiagnostic {
        pub folder_name: String,
        /// Rows of `community_packages` for that folder. If empty,
        /// the package is not even scanned into the DB.
        pub package: Option<DiagPackage>,
        /// Match in the `airports` table by the package's ICAO.
        /// `None` if the ICAO is not in OurAirports (or the package
        /// has no ICAO).
        pub airport_match: Option<DiagAirport>,
        /// Rows of `addons` with the same ICAO. It serves to see which
        /// versions the catalog has cached.
        pub catalog_entries: Vec<DiagCatalog>,
        /// Rows in `update_check_cache` for this ICAO — useful to
        /// see whether the refresh is skipping the query due to the TTL.
        pub cache_entries: Vec<DiagCache>,
        /// Reason why the update is **not** showing up, in
        /// plain language. `None` when there is a visible update.
        pub blocker: Option<String>,
        /// If everything is fine and there is an update, the details that
        /// would be emitted in the notifications panel.
        pub would_emit: Option<DiagWouldEmit>,
    }

    #[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
    #[serde(rename_all = "camelCase")]
    pub struct DiagPackage {
        pub icao: Option<String>,
        pub package_version: Option<String>,
        pub content_type: Option<String>,
        pub title: String,
    }

    #[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
    #[serde(rename_all = "camelCase")]
    pub struct DiagAirport {
        pub icao: String,
        pub name: String,
    }

    #[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
    #[serde(rename_all = "camelCase")]
    pub struct DiagCatalog {
        pub source: String,
        pub addon_id: String,
        pub title: String,
        pub version: Option<String>,
        pub last_seen_at: String,
    }

    #[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
    #[serde(rename_all = "camelCase")]
    pub struct DiagCache {
        pub source: String,
        pub last_known_version: Option<String>,
        pub checked_at: String,
    }

    #[derive(Debug, Clone, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct DiagWouldEmit {
        pub installed_version: String,
        pub latest_version: String,
        pub source: String,
    }

    /// (v5.2.0) SQL predicate that excludes catalog entries
    /// labeled EXCLUSIVELY for the other simulator. MSFS 2024 sceneries
    /// and addons are NOT compatible with 2020 and vice versa, so
    /// offering a 2024 one as an "update" of a 2020 package (same
    /// ICAO+dev) was incorrect. The `addons` table is persistent and may
    /// contain rows from the other sim (from a previous session, or from cached
    /// "MSFS 2024" posts), hence the filter here and not only in the scrape.
    ///
    /// Conservative on purpose: it keeps "MSFS 2020/2024" (compatible with
    /// both) and rows WITHOUT a label (`simulator` empty/NULL — e.g.
    /// Simplaza aircraft). It only discards what is marked solely for the
    /// opposite sim. Returns `&'static str` without a leading "AND".
    fn sim_catalog_filter() -> &'static str {
        if crate::sim::is_2024() {
            "NOT (COALESCE(a.simulator,'') LIKE '%2020%' AND COALESCE(a.simulator,'') NOT LIKE '%2024%')"
        } else {
            "NOT (COALESCE(a.simulator,'') LIKE '%2024%' AND COALESCE(a.simulator,'') NOT LIKE '%2020%')"
        }
    }

    pub async fn catalog_versions_for_community(
        pool: &SqlitePool,
    ) -> anyhow::Result<Vec<UpdateCandidate>> {
        // **SCENERY: ICAO + creator/developer match** — matching by
        // ICAO alone allowed false positives like "Aerosoft EBBR
        // v1.0.5 → JustSim v1.1.0". Now we require the manifest's creator
        // to match by substring (case-insensitive) the catalog's
        // developer.
        let sim_filter = sim_catalog_filter();
        let scenery_sql = format!(
            "{}\n              AND {}",
            r#"
            SELECT cp.folder_name        AS folder_name,
                   cp.title              AS title,
                   UPPER(cp.icao)        AS icao,
                   cp.package_version    AS installed_version,
                   a.version             AS catalog_version,
                   a.source              AS catalog_source,
                   a.id                  AS catalog_addon_id,
                   a.page_url            AS catalog_page_url,
                   a.name                AS catalog_name,
                   a.image_url           AS catalog_image_url,
                   cp.creator            AS creator,
                   a.developer           AS developer
            FROM community_packages cp
            INNER JOIN addons a    ON UPPER(a.icao)  = UPPER(cp.icao)
            INNER JOIN airports ap ON ap.icao        = UPPER(cp.icao)
            WHERE cp.package_version IS NOT NULL AND cp.package_version <> ''
              AND a.version IS NOT NULL AND a.version <> ''
              AND UPPER(cp.content_type) = 'SCENERY'
              AND cp.creator IS NOT NULL AND cp.creator <> ''
              AND a.developer IS NOT NULL AND a.developer <> ''
              -- (v4.16.3) The creator↔developer match is done in RUST
              -- (compute_available), normalized to alphanumerics only —
              -- robust against Unicode dashes (catalogue "MK–STUDIOS" en dash
              -- vs manifest "MK-STUDIOS" ASCII), which SQL's INSTR missed.
              -- Here we only require both fields to be non-empty.
            "#,
            sim_filter
        );
        let scenery = sqlx::query_as::<_, UpdateCandidate>(&scenery_sql)
        .fetch_all(pool)
        .await?;

        // **AIRCRAFT/INSTRUMENT/MISC: creator + title** —
        // Simplaza mostly distributes aircraft; its updates never
        // appeared when the detector required ICAO + airports.
        // Match by: creator matches AND the catalog name is a
        // substring of the title (or vice versa).
        //
        // **Anti-false-positive filters** (in order of impact):
        //
        //   1. Livery/sound/etc asymmetry — the bug the user
        //      reported: having PMDG 737-600 (base aircraft) in Community
        //      made "Boeing 737-600 Liveries by PMDG" appear as an
        //      update because both have "737-600" in the name and
        //      "PMDG" as creator. A base aircraft can NEVER be
        //      "updated" by a livery pack — they are different
        //      artifacts. The token list covers the content-type
        //      tags the community uses by convention.
        //
        //   2. `LENGTH(cp.title) >= 6` — a title of 1-2 generic
        //      words ("Liveries", "Mods", "Pack") matches with
        //      almost any addon from the same creator.
        //
        //   3. Blacklist of trivial titles (case-insensitive).
        // Rules for AIRCRAFT/INSTRUMENT/MISC (v0.1.9, much more
        // strict than v0.1.8):
        //
        //   1. The manifest's creator matches the catalog's developer
        //      (bidirectional substring).
        //   2. There is an EXISTS in `installed_addons` that links the folder
        //      to this specific addon_id. This means the user
        //      DOWNLOADED this package via the app — we are not
        //      guessing via a title heuristic.
        //   3. If there is NO explicit link, we still accept but with
        //      aggressive filters: token overlap >= 60% of the
        //      catalog name, AND all the anti-category ones
        //      (livery/sound/preset/etc) must pass.
        //
        // The user reported as a v0.1.8 bug: they had the PMDG 737-600
        // base aircraft installed and a livery pack from the catalog showed up as an "update".
        // Although the asymmetric filter was there
        // (and should catch that), the real case failed.
        // v0.1.9: when there is NO explicit link, we REQUIRE a length
        // overlap + ABSENCE of "category" words in the
        // catalog name (not asymmetric — we directly
        // reject any livery/sound/preset/mod/paint/
        // texture/profile/config in a.name if the installed package
        // was not linked by the user).
        let aircraft_sql = format!(
            "{}\n              AND {}",
            r#"
            SELECT cp.folder_name        AS folder_name,
                   cp.title              AS title,
                   COALESCE(UPPER(cp.icao), '') AS icao,
                   cp.package_version    AS installed_version,
                   a.version             AS catalog_version,
                   a.source              AS catalog_source,
                   a.id                  AS catalog_addon_id,
                   a.page_url            AS catalog_page_url,
                   a.name                AS catalog_name,
                   a.image_url           AS catalog_image_url,
                   cp.creator            AS creator,
                   a.developer           AS developer
            FROM community_packages cp
            INNER JOIN addons a ON
              cp.creator IS NOT NULL AND cp.creator <> ''
              AND a.developer IS NOT NULL AND a.developer <> ''
              -- (v4.16.3) The creator↔developer match is done in RUST
              -- (compute_available), robust against Unicode dashes. Here we
              -- only require non-empty fields + the model/title match below.
              AND (
                INSTR(LOWER(a.name), LOWER(cp.title)) > 0
                OR INSTR(LOWER(cp.title), LOWER(a.name)) > 0
                -- Shared aircraft-model token. SQLite GLOB is
                -- limited but enough for the most common models
                -- that get updates: A3xx, A350, 737/738/739,
                -- 747, 777, etc. The idea: both sides contain
                -- the same pattern. E.g. cp.title="iniBuilds A350-900"
                -- and a.name="Airbus A350" share "a350".
                OR (LOWER(cp.title) GLOB '*a350*' AND LOWER(a.name) GLOB '*a350*')
                OR (LOWER(cp.title) GLOB '*a330*' AND LOWER(a.name) GLOB '*a330*')
                OR (LOWER(cp.title) GLOB '*a320*' AND LOWER(a.name) GLOB '*a320*')
                OR (LOWER(cp.title) GLOB '*a319*' AND LOWER(a.name) GLOB '*a319*')
                OR (LOWER(cp.title) GLOB '*a321*' AND LOWER(a.name) GLOB '*a321*')
                OR (LOWER(cp.title) GLOB '*a380*' AND LOWER(a.name) GLOB '*a380*')
                OR (LOWER(cp.title) GLOB '*737-700*' AND LOWER(a.name) GLOB '*737-700*')
                OR (LOWER(cp.title) GLOB '*737-800*' AND LOWER(a.name) GLOB '*737-800*')
                OR (LOWER(cp.title) GLOB '*737-900*' AND LOWER(a.name) GLOB '*737-900*')
                OR (LOWER(cp.title) GLOB '*747-400*' AND LOWER(a.name) GLOB '*747-400*')
                OR (LOWER(cp.title) GLOB '*747-8*' AND LOWER(a.name) GLOB '*747-8*')
                OR (LOWER(cp.title) GLOB '*777-200*' AND LOWER(a.name) GLOB '*777-200*')
                OR (LOWER(cp.title) GLOB '*777-300*' AND LOWER(a.name) GLOB '*777-300*')
                -- (25/10) The freighter: PMDG calls it "777F" in the manifest
                -- and aerohub "Boeing 777-Freighter".
                OR ((LOWER(cp.title) GLOB '*777f*' OR LOWER(cp.title) GLOB '*777*freighter*') AND (LOWER(a.name) GLOB '*777f*' OR LOWER(a.name) GLOB '*777*freighter*'))
                OR (LOWER(cp.title) GLOB '*cessna*172*' AND LOWER(a.name) GLOB '*cessna*172*')
                OR (LOWER(cp.title) GLOB '*787-8*' AND LOWER(a.name) GLOB '*787-8*')
                OR (LOWER(cp.title) GLOB '*787-9*' AND LOWER(a.name) GLOB '*787-9*')
                OR (LOWER(cp.title) GLOB '*787-10*' AND LOWER(a.name) GLOB '*787-10*')
              )
            WHERE cp.package_version IS NOT NULL AND cp.package_version <> ''
              AND a.version IS NOT NULL AND a.version <> ''
              AND UPPER(cp.content_type) IN ('AIRCRAFT', 'INSTRUMENT', 'MISC')
              AND LENGTH(cp.title) >= 6
              AND LOWER(cp.title) NOT IN (
                'liveries', 'livery', 'sounds', 'sound pack', 'mods', 'mod',
                'pack', 'addon', 'tweak', 'fix', 'pro', 'premium', 'enhanced',
                'preset', 'presets', 'config', 'configs', 'profile', 'profiles'
              )
              AND (
                -- Case A: the user installed this addon through our
                -- app (strong signal — addon_id linked).
                EXISTS (
                  SELECT 1 FROM installed_addons ia
                  WHERE ia.addon_id = a.id
                    AND (
                      ia.name = cp.folder_name
                      OR ia.install_path LIKE ('%' || cp.folder_name)
                      OR ia.install_path LIKE ('%' || cp.folder_name || '%')
                    )
                )
                OR
                -- Case B: no explicit link, so several checks are
                -- required before trusting the heuristic match.
                -- The match can come from a substring (short name
                -- variants) or from a shared aircraft-model token
                -- (e.g. "iniBuilds A350-900" ↔ "Airbus A350", which
                -- share no substring but the aircraft family).
                -- In both sub-cases we require the ABSENCE of
                -- category words (livery/sound/etc) in a.name to
                -- avoid livery→aircraft matches.
                (
                  -- Sub-caso B.1: substring + token overlap >= 60%.
                  -- Evita matches "Boeing 737-600" (14 chars) con
                  -- "Boeing 737-600 Liveries by PMDG" (32 chars,
                  -- overlap 14/32 = 43%).
                  (
                    INSTR(LOWER(a.name), LOWER(cp.title)) > 0
                    AND LENGTH(cp.title) * 100 / NULLIF(LENGTH(a.name), 0) >= 60
                  )
                  OR (
                    INSTR(LOWER(cp.title), LOWER(a.name)) > 0
                    AND LENGTH(a.name) * 100 / NULLIF(LENGTH(cp.title), 0) >= 60
                  )
                  OR
                  -- Sub-case B.2 (v0.1.18): shared aircraft-model
                  -- token. The JOIN already accepted it by GLOB but the
                  -- v0.1.17 WHERE rejected it because neither was a
                  -- substring of the other. Reported bug: "iniBuilds
                  -- A350-900" vs "Airbus A350" did not show as an update.
                  (LOWER(cp.title) GLOB '*a350*' AND LOWER(a.name) GLOB '*a350*')
                  OR (LOWER(cp.title) GLOB '*a330*' AND LOWER(a.name) GLOB '*a330*')
                  OR (LOWER(cp.title) GLOB '*a320*' AND LOWER(a.name) GLOB '*a320*')
                  OR (LOWER(cp.title) GLOB '*a319*' AND LOWER(a.name) GLOB '*a319*')
                  OR (LOWER(cp.title) GLOB '*a321*' AND LOWER(a.name) GLOB '*a321*')
                  OR (LOWER(cp.title) GLOB '*a380*' AND LOWER(a.name) GLOB '*a380*')
                  OR (LOWER(cp.title) GLOB '*737-700*' AND LOWER(a.name) GLOB '*737-700*')
                  OR (LOWER(cp.title) GLOB '*737-800*' AND LOWER(a.name) GLOB '*737-800*')
                  OR (LOWER(cp.title) GLOB '*737-900*' AND LOWER(a.name) GLOB '*737-900*')
                  OR (LOWER(cp.title) GLOB '*747-400*' AND LOWER(a.name) GLOB '*747-400*')
                  OR (LOWER(cp.title) GLOB '*747-8*' AND LOWER(a.name) GLOB '*747-8*')
                  OR (LOWER(cp.title) GLOB '*777-200*' AND LOWER(a.name) GLOB '*777-200*')
                  OR (LOWER(cp.title) GLOB '*777-300*' AND LOWER(a.name) GLOB '*777-300*')
                  -- (25/10) The freighter: PMDG calls it "777F" in the manifest
                  -- and aerohub "Boeing 777-Freighter".
                  OR ((LOWER(cp.title) GLOB '*777f*' OR LOWER(cp.title) GLOB '*777*freighter*') AND (LOWER(a.name) GLOB '*777f*' OR LOWER(a.name) GLOB '*777*freighter*'))
                  OR (LOWER(cp.title) GLOB '*cessna*172*' AND LOWER(a.name) GLOB '*cessna*172*')
                  OR (LOWER(cp.title) GLOB '*787-8*' AND LOWER(a.name) GLOB '*787-8*')
                  OR (LOWER(cp.title) GLOB '*787-9*' AND LOWER(a.name) GLOB '*787-9*')
                  OR (LOWER(cp.title) GLOB '*787-10*' AND LOWER(a.name) GLOB '*787-10*')
                )
                AND
                -- Absence of category tokens in the catalogue
                -- name (livery/sound/preset/mod/paint/etc).
                -- If the catalogue entry is one of those, case B does NOT apply.
                NOT (
                  LOWER(a.name) LIKE '%liveries%'
                  OR LOWER(a.name) LIKE '%livery%'
                  OR LOWER(a.name) LIKE '%paint%'
                  OR LOWER(a.name) LIKE '%texture%'
                  OR LOWER(a.name) LIKE '%sounds%'
                  OR LOWER(a.name) LIKE '%sound pack%'
                  OR LOWER(a.name) LIKE '%soundpack%'
                  OR LOWER(a.name) LIKE '%preset%'
                  OR LOWER(a.name) LIKE '%profile%'
                  OR LOWER(a.name) LIKE '%config%'
                  OR LOWER(a.name) LIKE '%mod %'
                  OR LOWER(a.name) LIKE '% mod'
                  OR LOWER(a.name) LIKE '%tweak%'
                  OR LOWER(a.name) LIKE '%enhancement%'
                  OR LOWER(a.name) LIKE '%pack%'
                )
              )
            "#,
            sim_filter
        );
        let aircraft = sqlx::query_as::<_, UpdateCandidate>(&aircraft_sql)
        .fetch_all(pool)
        .await?;

        let mut all = scenery;
        all.extend(aircraft);
        Ok(all)
    }

    // ─────────── download_jobs (v0.1.21 — resume after close) ───────────

    /// Persists a job's current state — used both when creating
    /// and when updating. INSERT OR REPLACE so that each call
    /// is idempotent and simple.
    ///
    /// `created_at` is respected on updates (it is not overwritten with
    /// `now`) — the caller passes the job's original value.
    pub async fn upsert_download_job(
        pool: &SqlitePool,
        job: &DownloadJob,
    ) -> anyhow::Result<()> {
        let phase = phase_to_str(&job.phase);
        sqlx::query(
            r#"
            INSERT INTO download_jobs (
                id, addon_id, addon_title, source, method_kind, method_name,
                url, phase, bytes_total, bytes_done, speed_bps, eta_seconds,
                message, error, install_path, created_at, updated_at, resume, image_url, replaces
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, datetime('now'), ?17, ?18, ?19
            )
            ON CONFLICT(id) DO UPDATE SET
                addon_id     = excluded.addon_id,
                addon_title  = excluded.addon_title,
                source       = excluded.source,
                method_kind  = excluded.method_kind,
                method_name  = excluded.method_name,
                url          = excluded.url,
                phase        = excluded.phase,
                bytes_total  = excluded.bytes_total,
                bytes_done   = excluded.bytes_done,
                speed_bps    = excluded.speed_bps,
                eta_seconds  = excluded.eta_seconds,
                message      = excluded.message,
                error        = excluded.error,
                install_path = excluded.install_path,
                resume       = excluded.resume,
                image_url    = excluded.image_url,
                replaces     = excluded.replaces,
                updated_at   = datetime('now')
            "#,
        )
        .bind(&job.id)
        .bind(&job.addon_id)
        .bind(&job.addon_title)
        .bind(&job.source)
        .bind(&job.method_kind)
        .bind(&job.method_name)
        .bind(&job.url)
        .bind(phase)
        .bind(job.bytes_total as i64)
        .bind(job.bytes_done as i64)
        .bind(job.speed_bps as i64)
        .bind(job.eta_seconds.map(|n| n as i64))
        .bind(&job.message)
        .bind(&job.error)
        .bind(&job.install_path)
        .bind(&job.created_at)
        .bind(&job.resume)
        .bind(&job.image_url)
        .bind(&job.replaces)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Deletes the job from the DB. The manager invokes it when the user
    /// presses "✕" on an entry in the downloads panel.
    pub async fn delete_download_job(pool: &SqlitePool, id: &str) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM download_jobs WHERE id = ?1")
            .bind(id)
            .execute(pool)
            .await?;
        Ok(())
    }

    /// Reads all the persisted jobs. Stable order by `created_at`
    /// so the UI paints them as the user left them before
    /// closing. Rows with unknown phases are ignored (defense
    /// against future enum changes).
    pub async fn list_download_jobs(pool: &SqlitePool) -> anyhow::Result<Vec<DownloadJob>> {
        let rows: Vec<DownloadJobRow> = sqlx::query_as(
            r#"
            SELECT id, addon_id, addon_title, source, method_kind, method_name,
                   url, phase, bytes_total, bytes_done, speed_bps, eta_seconds,
                   message, error, install_path, created_at, resume, image_url, replaces
            FROM download_jobs
            ORDER BY created_at ASC
            "#,
        )
        .fetch_all(pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let Some(phase) = phase_from_str(&r.phase) else {
                tracing::warn!("download_jobs: phase desconocida '{}' en id={}", r.phase, r.id);
                continue;
            };
            let mut job = DownloadJob {
                id: r.id,
                addon_id: r.addon_id,
                addon_title: r.addon_title,
                source: r.source,
                method_kind: r.method_kind,
                method_name: r.method_name,
                url: r.url,
                phase,
                bytes_total: r.bytes_total as u64,
                bytes_done: r.bytes_done as u64,
                speed_bps: r.speed_bps as u64,
                eta_seconds: r.eta_seconds.map(|n| n as u64),
                message: r.message,
                error: r.error,
                install_path: r.install_path,
                created_at: r.created_at,
                image_url: r.image_url,
                pausable: false,
                resumable: false,
                resume: r.resume,
                replaces: r.replaces,
            };
            job.refresh_flags();
            out.push(job);
        }
        Ok(out)
    }

    /// (25/10) Addon image from the catalog (for its row in Downloads).
    pub async fn addon_image(pool: &SqlitePool, addon_id: &str) -> Option<String> {
        sqlx::query_scalar::<_, Option<String>>("SELECT image_url FROM addons WHERE id = ?1")
            .bind(addon_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
            .flatten()
            .filter(|u| !u.is_empty())
    }

    #[derive(sqlx::FromRow)]
    struct DownloadJobRow {
        id: String,
        addon_id: String,
        addon_title: String,
        source: String,
        method_kind: String,
        method_name: String,
        url: String,
        phase: String,
        bytes_total: i64,
        bytes_done: i64,
        speed_bps: i64,
        eta_seconds: Option<i64>,
        message: Option<String>,
        error: Option<String>,
        install_path: Option<String>,
        created_at: String,
        resume: Option<String>,
        image_url: Option<String>,
        replaces: Option<String>,
    }

    fn phase_to_str(p: &crate::download::DownloadPhase) -> &'static str {
        use crate::download::DownloadPhase::*;
        match p {
            Queued      => "queued",
            Resolving   => "resolving",
            Downloading => "downloading",
            Paused      => "paused",
            Installing  => "installing",
            Completed   => "completed",
            Cancelled   => "cancelled",
            Error       => "error",
        }
    }

    fn phase_from_str(s: &str) -> Option<crate::download::DownloadPhase> {
        use crate::download::DownloadPhase::*;
        Some(match s {
            "queued"      => Queued,
            "resolving"   => Resolving,
            "downloading" => Downloading,
            "paused"      => Paused,
            "installing"  => Installing,
            "completed"   => Completed,
            "cancelled"   => Cancelled,
            "error"       => Error,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A migration that already ran on users' databases never changes: its
    /// new text would never run there. Each one is pinned in
    /// `migrations.lock` (SHA-256 of its text with LF line endings); a new
    /// migration gets its line when it is added.
    #[test]
    fn released_migrations_keep_their_text() {
        use sha2::{Digest, Sha256};
        let pinned: std::collections::HashMap<i64, &str> = include_str!("migrations.lock")
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .map(|l| {
                let (v, h) = l.split_once(' ').expect("`<version> <sha256>`");
                (v.parse().expect("version"), h.trim())
            })
            .collect();
        let mut problems = Vec::new();
        for m in sqlx::migrate!("./migrations").iter() {
            let hash = format!("{:x}", Sha256::digest(m.sql.replace("\r\n", "\n").as_bytes()));
            match pinned.get(&m.version) {
                Some(h) if *h == hash => {}
                Some(_) => problems.push(format!("migration {} ({}) changed after it was pinned", m.version, m.description)),
                None => problems.push(format!("pin the new migration in db/migrations.lock: {} {hash}", m.version)),
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    #[test]
    fn only_line_endings_count_as_the_same_migration() {
        use sha2::{Digest, Sha384};
        let crlf_stored = Sha384::digest(b"CREATE TABLE t (a);\r\nCREATE INDEX i ON t(a);\r\n").to_vec();
        assert!(line_endings_only("CREATE TABLE t (a);\nCREATE INDEX i ON t(a);\n", &crlf_stored));
        assert!(!line_endings_only("CREATE TABLE t (a, b);\nCREATE INDEX i ON t(a);\n", &crlf_stored));
    }
}
