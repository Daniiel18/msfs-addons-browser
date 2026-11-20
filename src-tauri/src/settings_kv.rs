//! The `settings` key/value table, read and written one way. Every write
//! stamps `updated_at`: the cross-PC ledger keeps the newest value of the
//! settings that travel between PCs (`ledger_sync::synced_setting`), so a
//! write that kept the old stamp could lose to an older value elsewhere.

use sqlx::SqlitePool;

/// The value stored under `key`; `None` when unset or unreadable.
pub async fn get(pool: &SqlitePool, key: &str) -> Option<String> {
    try_get(pool, key).await.ok().flatten()
}

/// Like [`get`], with read errors reported.
pub async fn try_get(pool: &SqlitePool, key: &str) -> anyhow::Result<Option<String>> {
    Ok(sqlx::query_scalar("SELECT value FROM settings WHERE key = ?1")
        .bind(key)
        .fetch_optional(pool)
        .await?)
}

/// Stores `value` under `key` and stamps `updated_at`.
pub async fn set(pool: &SqlitePool, key: &str, value: &str) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, datetime('now'))
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn a_write_stores_the_value_and_moves_the_stamp_forward() {
        let pool = db().await;
        assert_eq!(get(&pool, "mx_wear_rate").await, None);
        sqlx::query("INSERT INTO settings (key, value, updated_at) VALUES ('mx_wear_rate', '3', '2000-01-01 00:00:00')")
            .execute(&pool)
            .await
            .unwrap();
        set(&pool, "mx_wear_rate", "2.5").await.unwrap();
        assert_eq!(get(&pool, "mx_wear_rate").await.as_deref(), Some("2.5"));
        let stamp: String = sqlx::query_scalar("SELECT updated_at FROM settings WHERE key = 'mx_wear_rate'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(stamp.as_str() > "2000-01-01 00:00:00", "the ledger needs the new stamp: {stamp}");
    }
}
