use std::fs;
use std::path::Path;

fn main() {
    // (v3.5.0 F2) Recompile when the migrations change. `sqlx::migrate!`
    // embeds the `.sql` files in the binary at compile time, but
    // Cargo does not know it has to invalidate the incremental cache when a
    // new file appears in `migrations/`. Without this, adding `019_*.sql`
    // and rebuilding returns the binary with the OLD migrations list
    // (because the cached .rlib is still valid from Cargo's POV) and
    // the new column is never created in production. The bug showed up as
    // «no such column: external_id» after adding migration 019.
    println!("cargo:rerun-if-changed=migrations");

    // (v3.1.1) Injects OAuth secrets from `secrets.local.toml` into the
    // build environment. The file is gitignored so that
    // GitHub secret scanning does not block the push. The local build
    // reads it and exports the values as env vars; `option_env!` in
    // `cloud_sync.rs` picks them up and embeds them in the binary.
    //
    // Expected format (simple TOML, one key per line):
    //   SIMFLEET_GOOGLE_CLIENT_ID = "xxx.apps.googleusercontent.com"
    //   SIMFLEET_GOOGLE_CLIENT_SECRET = "GOCSPX-xxx"
    //
    // If the file does not exist, it is not fatal — the `option_env!` stay
    // as `None` and the app rejects OAuth with a clear message.
    let secrets_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("secrets.local.toml");
    println!("cargo:rerun-if-changed=secrets.local.toml");
    if let Ok(content) = fs::read_to_string(&secrets_path) {
        // Minimal parser: KEY = "VALUE" (with or without spaces and with or without
        // quotes). It is not full TOML — only what we need.
        let pairs: Vec<(String, String)> = content
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches('"').trim_matches('\x27').to_string()))
            .filter(|(k, v)| !k.is_empty() && !v.is_empty())
            .collect();
        // (v8.3) Activation code: it encrypts the OpenSky keys and is NOT
        // embedded. Without it (or without typing it in Settings) they cannot be used.
        let activation = pairs
            .iter()
            .find(|(k, _)| k == "SIMFLEET_OPENSKY_ACTIVATION")
            .map(|(_, v)| v.clone());
        for (key, value) in &pairs {
            if key == "SIMFLEET_OPENSKY_ACTIVATION" {
                continue;
            }
            // (v8.3 · Stage 6.2a) The OpenSky keys are ENCRYPTED in the
            // binary (`SIMFLEET_OPENSKY_*_X`), never in plain text. They are
            // decrypted by `opensky::embedded_credentials`.
            if key.starts_with("SIMFLEET_OPENSKY_") {
                println!("cargo:rustc-env={}_X={}", key, seal(value, activation.as_deref()));
            } else {
                println!("cargo:rustc-env={}={}", key, value);
            }
        }
    }

    tauri_build::build();
}

/// Encrypts `value` with an XOR stream (splitmix64).
///
/// - Without an activation code: a random per-build seed, which travels with the
///   data (`seed:encrypted`). It only prevents reading it at a glance in the `.exe`.
/// - With a code (v8.3): the key comes from the code (stretched 20,000 rounds with
///   a random salt) and the code is NOT in the binary: `v2:salt:check:encrypted`
///   (`check` = FNV-1a of the text, to know whether the code is correct).
///
/// Must match `opensky::unseal`.
fn seal(value: &str, activation: Option<&str>) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    h.write_u128(nanos);
    let random = h.finish();
    let xor = |mut state: u64| -> String {
        value
            .bytes()
            .map(|b| format!("{:02x}", b ^ (splitmix64(&mut state) >> 24) as u8))
            .collect()
    };
    match activation {
        None => format!("{random:016x}:{}", xor(random)),
        Some(code) => {
            let key = stretch(code, random);
            format!("v2:{random:016x}:{:016x}:{}", fnv64(value.as_bytes()), xor(key))
        }
    }
}

/// Normalized activation code: only letters and digits, in uppercase.
fn normalize_code(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase()
}

/// Key derived from the code (+ salt), stretched to make brute force more expensive.
fn stretch(code: &str, salt: u64) -> u64 {
    let code = normalize_code(code);
    let mut s = salt;
    for _ in 0..20_000 {
        for b in code.bytes() {
            s = (s ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
        splitmix64(&mut s);
    }
    s
}

fn fnv64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h = (h ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn splitmix64(s: &mut u64) -> u64 {
    *s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *s;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}
