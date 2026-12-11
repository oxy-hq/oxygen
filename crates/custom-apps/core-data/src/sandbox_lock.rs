//! The advisory-lock key of one sandbox's background work: a teardown, a
//! migrations task, a subscription or schedule reconcile. The lock that holds
//! it (`custom_apps_sandboxes::lock::SandboxLock` in the surface) and the
//! reconciles that take a transaction lock under it share this one key space.

use uuid::Uuid;

/// Tells this lock apart from every other advisory lock in the database.
const SANDBOX_LOCK_SALT: i64 = 0x7361_6e64_626f_7865; // "sandboxe"

/// The advisory-lock key of one sandbox: FNV-1a over the app's id and the
/// sandbox's name.
pub fn lock_key(app_id: Uuid, environment: &str) -> i64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in app_id.as_bytes().iter().chain(environment.as_bytes()) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (hash as i64) ^ SANDBOX_LOCK_SALT
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One key per (app, sandbox): another sandbox of the app, the same name
    /// in another app, and a name this one is a prefix of all lock apart.
    #[test]
    fn each_sandbox_has_a_key_of_its_own() {
        let (app, other) = (Uuid::from_u128(7), Uuid::from_u128(8));
        let key = lock_key(app, "dev-a1");
        assert_eq!(key, lock_key(app, "dev-a1"), "stable");
        for (id, name) in [(app, "dev-b2"), (other, "dev-a1"), (app, "dev-a1-b")] {
            assert_ne!(key, lock_key(id, name), "{id} {name}");
        }
    }
}
