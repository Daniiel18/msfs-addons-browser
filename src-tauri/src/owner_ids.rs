//! Private account identifiers (SHA-256 hashes).
//!
//! This repository is PUBLIC, so the emails of the accounts that
//! use the "private" features (cloud sync allowlist + owner
//! detection for ownership filters / pilot identity) are NOT
//! stored in the clear: only their SHA-256 hash, of the normalized email
//! (trim + lowercase). Comparing by hash equality preserves
//! exactly the previous allowlist / detection behavior,
//! without exposing the addresses. To authorize a new account it is enough
//! to add its hash here and recompile.

use sha2::{Digest, Sha256};

/// SHA-256 (lowercase hex) of the normalized email (trim + lowercase).
pub fn email_hash(email: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(email.trim().to_lowercase().as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Cuentas autorizadas a sincronizar con Google Drive (cloud sync).
const SYNC_WHITELIST_SHA256: &[&str] = &[
    "49ea667c377c19574300ebe1945be5c0afd3aee066a48a0f712164537a6bf5a6",
    "e556446ffdc7dda7b2b6c764e5792bf1a5c106b5433aeada09aaf5698fbc8220",
    "f6640e6841741ce28526326e9ac6a75f72008d4575a12bb426ecfe4a61898670",
];

/// Owner accounts (OFP ownership filters / pilot identity).
const OWNER_SHA256: &[&str] = &[
    "e556446ffdc7dda7b2b6c764e5792bf1a5c106b5433aeada09aaf5698fbc8220",
    "f6640e6841741ce28526326e9ac6a75f72008d4575a12bb426ecfe4a61898670",
];

/// Is the email authorized for cloud sync? (equivalent to the old
/// `WHITELIST_EMAILS.contains`, but comparing hashes).
pub fn is_sync_authorized(email: &str) -> bool {
    let h = email_hash(email);
    SYNC_WHITELIST_SHA256.contains(&h.as_str())
}

/// Does the email belong to the owner? (equivalent to the old `OWNER_EMAILS`
/// / to the substring `contains("jose.daniel")`).
pub fn is_owner(email: &str) -> bool {
    let h = email_hash(email);
    OWNER_SHA256.contains(&h.as_str())
}
