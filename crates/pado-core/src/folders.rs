//! Per-folder data in the data folder: one stable, short name per open folder.
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// A short stable name for a folder, used to keep per-folder data in the app's data folder.
/// FNV-1a, because std's DefaultHasher may hash differently after a Rust update.
pub fn folder_key(root: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in root.trim_end_matches(['\\', '/']).to_lowercase().bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The name earlier versions used (DefaultHasher), to find data they left.
pub fn legacy_folder_key(root: &str) -> String {
    let mut h = DefaultHasher::new();
    root.trim_end_matches(['\\', '/']).to_lowercase().hash(&mut h);
    format!("{:016x}", h.finish())
}

/// `base/<folder key>`. Data an earlier version kept under the legacy name moves there first.
pub fn folder_dir(base: &Path, root: &str) -> PathBuf {
    let dir = base.join(folder_key(root));
    let old = base.join(legacy_folder_key(root));
    if !dir.exists() && old.is_dir() {
        let _ = std::fs::rename(&old, &dir);
    }
    dir
}

