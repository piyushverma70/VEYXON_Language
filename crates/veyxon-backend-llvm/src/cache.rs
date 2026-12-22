use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CACHE_SCHEMA: &str = "veyxon-cache-v1";
pub const CACHE_ABI_TAG: &str = "veyxon-native-abi-m7.4-v1";

/// Pure-Rust deterministic SHA-256 implementation (FIPS 180-4) with zero external crates.
pub struct Sha256 {
    state: [u32; 8],
    bit_len: u64,
    buf: [u8; 64],
    buf_len: usize,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            bit_len: 0,
            buf: [0; 64],
            buf_len: 0,
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.bit_len = self.bit_len.wrapping_add((data.len() as u64) * 8);
        let mut idx = 0usize;
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            idx += take;
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while idx + 64 <= data.len() {
            let block: [u8; 64] = data[idx..idx + 64].try_into().unwrap();
            self.compress(&block);
            idx += 64;
        }
        if idx < data.len() {
            let rem = data.len() - idx;
            self.buf[..rem].copy_from_slice(&data[idx..]);
            self.buf_len = rem;
        }
    }

    /// Hash a length-prefixed field to guarantee unambiguous concatenation.
    pub fn update_field(&mut self, tag: &str, value: &[u8]) {
        self.update(&(tag.len() as u64).to_le_bytes());
        self.update(tag.as_bytes());
        self.update(&(value.len() as u64).to_le_bytes());
        self.update(value);
    }

    pub fn finalize_hex(mut self) -> String {
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&self.bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write as _;
            let _ = write!(out, "{:08x}", word);
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(Self::K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize_hex()
}

pub fn sha256_file(path: &Path) -> Result<String, std::io::Error> {
    let bytes = fs::read(path)?;
    Ok(sha256_hex(&bytes))
}

#[derive(Debug, Clone)]
pub struct CacheFingerprint {
    pub cache_key: String,
    pub compiler_version: String,
    pub cache_abi: String,
    pub target_id: String,
    pub target_triple: String,
    pub profile: String,
    pub opt_flags: String,
    pub debug_format: String,
    pub llvm_version: String,
    pub linker_version: String,
    pub rt_sha256: String,
    pub sources_sha256: String,
}

impl CacheFingerprint {
    #[allow(clippy::too_many_arguments)]
    pub fn compute(
        compiler_version: &str,
        target_id: &str,
        target_triple: &str,
        profile: &str,
        opt_flags: &str,
        debug_format: &str,
        llvm_version: &str,
        linker_version: &str,
        rt_sha256: &str,
        sources: &[(String, String)],
    ) -> Self {
        let mut sorted: BTreeMap<String, String> = BTreeMap::new();
        for (path, content_or_hash) in sources {
            let normalized = path.replace('\\', "/");
            sorted.insert(normalized, sha256_hex(content_or_hash.as_bytes()));
        }
        let mut src_hasher = Sha256::new();
        for (p, h) in &sorted {
            src_hasher.update_field("file", p.as_bytes());
            src_hasher.update_field("hash", h.as_bytes());
        }
        let sources_sha256 = src_hasher.finalize_hex();

        let mut h = Sha256::new();
        h.update_field("schema", CACHE_SCHEMA.as_bytes());
        h.update_field("compiler_version", compiler_version.as_bytes());
        h.update_field("cache_abi", CACHE_ABI_TAG.as_bytes());
        h.update_field("target_id", target_id.as_bytes());
        h.update_field("target_triple", target_triple.as_bytes());
        h.update_field("profile", profile.as_bytes());
        h.update_field("opt_flags", opt_flags.as_bytes());
        h.update_field("debug_format", debug_format.as_bytes());
        h.update_field("llvm_version", llvm_version.as_bytes());
        h.update_field("linker_version", linker_version.as_bytes());
        h.update_field("rt_sha256", rt_sha256.as_bytes());
        h.update_field("sources_sha256", sources_sha256.as_bytes());

        Self {
            cache_key: h.finalize_hex(),
            compiler_version: compiler_version.to_string(),
            cache_abi: CACHE_ABI_TAG.to_string(),
            target_id: target_id.to_string(),
            target_triple: target_triple.to_string(),
            profile: profile.to_string(),
            opt_flags: opt_flags.to_string(),
            debug_format: debug_format.to_string(),
            llvm_version: llvm_version.to_string(),
            linker_version: linker_version.to_string(),
            rt_sha256: rt_sha256.to_string(),
            sources_sha256,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CacheManifest {
    pub fields: BTreeMap<String, String>,
}

impl CacheManifest {
    pub fn from_artifacts(
        fp: &CacheFingerprint,
        ll_sha256: &str,
        bc_sha256: &str,
        opt_bc_sha256: &str,
        obj_sha256: &str,
        exe_sha256: &str,
    ) -> Self {
        let mut fields = BTreeMap::new();
        fields.insert("schema".into(), CACHE_SCHEMA.into());
        fields.insert("cache_key".into(), fp.cache_key.clone());
        fields.insert("compiler_version".into(), fp.compiler_version.clone());
        fields.insert("cache_abi".into(), fp.cache_abi.clone());
        fields.insert("target_id".into(), fp.target_id.clone());
        fields.insert("target_triple".into(), fp.target_triple.clone());
        fields.insert("profile".into(), fp.profile.clone());
        fields.insert("opt_flags".into(), fp.opt_flags.clone());
        fields.insert("debug_format".into(), fp.debug_format.clone());
        fields.insert("llvm_version".into(), fp.llvm_version.clone());
        fields.insert("linker_version".into(), fp.linker_version.clone());
        fields.insert("rt_sha256".into(), fp.rt_sha256.clone());
        fields.insert("sources_sha256".into(), fp.sources_sha256.clone());
        fields.insert("ll_sha256".into(), ll_sha256.into());
        fields.insert("bc_sha256".into(), bc_sha256.into());
        fields.insert("opt_bc_sha256".into(), opt_bc_sha256.into());
        fields.insert("obj_sha256".into(), obj_sha256.into());
        fields.insert("exe_sha256".into(), exe_sha256.into());
        Self { fields }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        let mut fields = BTreeMap::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((k, v)) = trimmed.split_once('=') else {
                return Err("malformed manifest line".to_string());
            };
            fields.insert(k.to_string(), v.to_string());
        }
        if fields.get("schema").map(String::as_str) != Some(CACHE_SCHEMA) {
            return Err("unexpected cache schema version".to_string());
        }
        if !fields.contains_key("cache_key") || !fields.contains_key("exe_sha256") {
            return Err("incomplete cache manifest".to_string());
        }
        Ok(Self { fields })
    }

    pub fn serialize(&self) -> String {
        let mut out = String::new();
        for (k, v) in &self.fields {
            use std::fmt::Write as _;
            let _ = writeln!(out, "{}={}", k, v.replace(['\r', '\n'], " "));
        }
        out
    }

    pub fn mismatch_reason(&self, fp: &CacheFingerprint) -> String {
        if self.fields.get("target_triple") != Some(&fp.target_triple) {
            return "target changed".to_string();
        }
        if self.fields.get("profile") != Some(&fp.profile)
            || self.fields.get("opt_flags") != Some(&fp.opt_flags)
            || self.fields.get("debug_format") != Some(&fp.debug_format)
        {
            return "build profile or compiler flags changed".to_string();
        }
        if self.fields.get("compiler_version") != Some(&fp.compiler_version)
            || self.fields.get("cache_abi") != Some(&fp.cache_abi)
        {
            return "VEYXON compiler or ABI version changed".to_string();
        }
        if self.fields.get("llvm_version") != Some(&fp.llvm_version)
            || self.fields.get("linker_version") != Some(&fp.linker_version)
        {
            return "LLVM or linker toolchain version changed".to_string();
        }
        if self.fields.get("rt_sha256") != Some(&fp.rt_sha256) {
            return "native runtime archive changed".to_string();
        }
        if self.fields.get("sources_sha256") != Some(&fp.sources_sha256) {
            return "source or imported module changed".to_string();
        }
        "cache key mismatch".to_string()
    }
}

pub enum CacheCheck {
    Hit {
        cache_key: String,
        exe_sha256: String,
        opt_level: &'static str,
    },
    Miss {
        cache_key: String,
        reason: String,
    },
}

pub fn verify_cached_build(
    work_dir: &Path,
    llvm_ir_path: &Path,
    bitcode_path: &Path,
    opt_bitcode_path: &Path,
    object_path: &Path,
    cached_exe_path: &Path,
    fp: &CacheFingerprint,
    opt_level: &'static str,
) -> CacheCheck {
    let manifest_path = work_dir.join("cache.manifest");
    let raw = match fs::read_to_string(&manifest_path) {
        Ok(s) => s,
        Err(_) => {
            return CacheCheck::Miss {
                cache_key: fp.cache_key.clone(),
                reason: "no prior cache entry".to_string(),
            };
        }
    };
    let manifest = match CacheManifest::parse(&raw) {
        Ok(m) => m,
        Err(err) => {
            return CacheCheck::Miss {
                cache_key: fp.cache_key.clone(),
                reason: format!("corrupted cache manifest ({})", err),
            };
        }
    };

    if manifest.fields.get("cache_key") != Some(&fp.cache_key) {
        return CacheCheck::Miss {
            cache_key: fp.cache_key.clone(),
            reason: manifest.mismatch_reason(fp),
        };
    }

    for (label, path, field) in [
        ("LLVM IR", llvm_ir_path, "ll_sha256"),
        ("LLVM bitcode", bitcode_path, "bc_sha256"),
        ("optimized bitcode", opt_bitcode_path, "opt_bc_sha256"),
        ("object file", object_path, "obj_sha256"),
        ("cached executable", cached_exe_path, "exe_sha256"),
    ] {
        let Some(expected) = manifest.fields.get(field) else {
            return CacheCheck::Miss {
                cache_key: fp.cache_key.clone(),
                reason: format!("corrupted cache manifest (missing {})", field),
            };
        };
        let Ok(actual) = sha256_file(path) else {
            return CacheCheck::Miss {
                cache_key: fp.cache_key.clone(),
                reason: format!("missing cached {}", label),
            };
        };
        if &actual != expected {
            return CacheCheck::Miss {
                cache_key: fp.cache_key.clone(),
                reason: format!("corrupted cached {} (checksum mismatch)", label),
            };
        }
    }

    CacheCheck::Hit {
        cache_key: fp.cache_key.clone(),
        exe_sha256: manifest.fields["exe_sha256"].clone(),
        opt_level,
    }
}

/// Write `bytes` atomically inside the same parent directory using a temp file + rename.
pub fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    write_atomic_mode(dest, bytes, false)
}

/// Write an executable file atomically and preserve `+x` permissions on Unix targets.
pub fn copy_executable_atomic(src: &Path, dest: &Path) -> Result<(), std::io::Error> {
    let bytes = fs::read(src)?;
    write_atomic_mode(dest, &bytes, true)
}

pub fn copy_atomic(src: &Path, dest: &Path) -> Result<(), std::io::Error> {
    let bytes = fs::read(src)?;
    write_atomic_mode(dest, &bytes, false)
}

fn write_atomic_mode(dest: &Path, bytes: &[u8], executable: bool) -> Result<(), std::io::Error> {
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)?;
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let file_name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("artifact");
    let tmp = parent.join(format!(".{}.tmp.{}.{}", file_name, process::id(), stamp));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        if executable {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = f.metadata()?.permissions();
                perms.set_mode(0o755);
                f.set_permissions(perms)?;
            }
        }
        f.sync_all()?;
    }
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    match fs::rename(&tmp, dest) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Maximum consecutive `PermissionDenied` retries on Windows for delete-pending lock files.
#[cfg(any(windows, test))]
const MAX_PERMISSION_DENIED_RETRIES: u32 = 20;

fn is_transient_lock_error(err: &std::io::Error, perm_denied_retries: &mut u32) -> bool {
    match err.kind() {
        std::io::ErrorKind::AlreadyExists => {
            *perm_denied_retries = 0;
            true
        }
        #[cfg(windows)]
        std::io::ErrorKind::PermissionDenied => {
            if *perm_denied_retries < MAX_PERMISSION_DENIED_RETRIES {
                *perm_denied_retries += 1;
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

/// File lock protecting concurrent `.veyxon-build/<target>/<profile>/<stem>` mutations.
pub struct BuildLock {
    lock_path: PathBuf,
}

impl BuildLock {
    pub fn acquire(work_dir: &Path) -> Result<Self, std::io::Error> {
        fs::create_dir_all(work_dir)?;
        let lock_path = work_dir.join(".build.lock");
        let mut perm_denied_retries = 0u32;
        // Concurrent native builds serialize on this lock; on slow
        // Windows CI four queued builds can each take seconds, so
        // wait up to ~180s instead of timing out after ~15s.
        for attempt in 0..18000 {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock_path)
            {
                Ok(mut f) => {
                    let _ = writeln!(f, "pid={}", process::id());
                    return Ok(Self { lock_path });
                }
                Err(e) if is_transient_lock_error(&e, &mut perm_denied_retries) => {
                    if attempt > 0 && attempt % 200 == 0 {
                        if let Ok(meta) = fs::metadata(&lock_path) {
                            if let Ok(modified) = meta.modified() {
                                if SystemTime::now()
                                    .duration_since(modified)
                                    .unwrap_or_default()
                                    > Duration::from_secs(240)
                                {
                                    let _ = fs::remove_file(&lock_path);
                                    continue;
                                }
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("timed out waiting for cache lock '{}'", lock_path.display()),
        ))
    }
}

impl Drop for BuildLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.lock_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn permission_denied_retries_are_bounded_and_platform_scoped() {
        let mut retries = 0;
        let already = std::io::Error::new(std::io::ErrorKind::AlreadyExists, "exists");
        assert!(is_transient_lock_error(&already, &mut retries));

        let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
        if cfg!(windows) {
            for _ in 0..MAX_PERMISSION_DENIED_RETRIES {
                assert!(is_transient_lock_error(&denied, &mut retries));
            }
            assert!(!is_transient_lock_error(&denied, &mut retries));
        } else {
            assert!(!is_transient_lock_error(&denied, &mut retries));
        }
    }

    #[test]
    fn build_lock_serializes_concurrent_acquisitions() {
        let dir = std::env::temp_dir().join(format!(
            "veyxon-build-lock-test-{}-{}",
            process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let active = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let dir_c = dir.clone();
            let active_c = Arc::clone(&active);
            handles.push(thread::spawn(move || {
                for _ in 0..5 {
                    let _guard = BuildLock::acquire(&dir_c).expect("acquire lock");
                    let prev = active_c.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(prev, 0, "BuildLock allowed concurrent holders");
                    thread::sleep(Duration::from_millis(2));
                    active_c.fetch_sub(1, Ordering::SeqCst);
                }
            }));
        }
        for h in handles {
            h.join().expect("worker thread");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
