use crate::unpacker::crypto::{
    crc32_ieee, ct_eq, decode_zip_filename, CngHmacSha1, StreamingHmacSha1, WinZipAesCtr,
    CRC32_TABLE,
};
use crate::unpacker::dictionary::ConflictPolicy;
use crate::CoreError;
use flate2::read::DeflateDecoder;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

pub const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024 * 1024; // 64 GiB
pub const MAX_FILE_COUNT: usize = 100_000;

/// Traditional PKWARE ZipCrypto stream cipher.
#[derive(Clone, Copy)]
pub struct ZipCrypto {
    k0: u32,
    k1: u32,
    k2: u32,
}

impl ZipCrypto {
    pub fn new(password: &[u8]) -> Self {
        let mut z = Self {
            k0: 0x1234_5678,
            k1: 0x2345_6789,
            k2: 0x3456_7890,
        };
        for &b in password {
            z.update(b);
        }
        z
    }

    #[inline]
    fn update(&mut self, c: u8) {
        self.k0 = CRC32_TABLE[((self.k0 ^ c as u32) & 0xFF) as usize] ^ (self.k0 >> 8);
        self.k1 = self.k1.wrapping_add(self.k0 & 0xFF);
        self.k1 = self.k1.wrapping_mul(134_775_813).wrapping_add(1);
        self.k2 = CRC32_TABLE[((self.k2 ^ (self.k1 >> 24)) & 0xFF) as usize] ^ (self.k2 >> 8);
    }

    #[inline]
    fn decrypt_byte(&self) -> u8 {
        let temp = (self.k2 | 2) & 0xFFFF;
        ((temp.wrapping_mul(temp ^ 1)) >> 8) as u8
    }

    #[inline]
    pub fn decrypt_in_place(&mut self, data: &mut [u8]) {
        for b in data.iter_mut() {
            let plain = *b ^ self.decrypt_byte();
            *b = plain;
            // PKWARE feeds plaintext byte into the key schedule!
            self.update(plain);
        }
    }
}

pub fn aes_key_len(strength: u8) -> Option<usize> {
    match strength {
        1 => Some(16),
        2 => Some(24),
        3 => Some(32),
        _ => None,
    }
}

pub fn aes_salt_len(strength: u8) -> Option<usize> {
    // WinZip AE-1/AE-2: salt is 8 / 12 / 16 bytes (NOT strength * 8)
    match strength {
        1 => Some(8),
        2 => Some(12),
        3 => Some(16),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZipEntryMeta {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_zip_slip: bool,
    pub encrypted: bool,
    pub flags: u16,
    pub method: u16,
    pub dos_time: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub local_header_offset: u64,
    pub aes_strength: u8,
    pub aes_version: u16,
    pub aes_actual_method: u16,
}

#[derive(Debug, Clone)]
pub enum ZipProbeResult {
    NotEncrypted,
    Matched(String),
    NotFound,
}

#[derive(Debug, Clone, Default)]
pub struct BuiltinZipReport {
    pub files_extracted: usize,
    pub bytes_extracted: u64,
    pub blocked_entries: usize,
    pub blocked_names: Vec<String>,
    pub skipped_conflicts: usize,
    pub internal_duplicate_names: usize,
    pub duplicate_logs: Vec<String>,
}

fn read_u16_le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn read_u32_le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn read_u64_le(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes([
        b[o], b[o + 1], b[o + 2], b[o + 3], b[o + 4], b[o + 5], b[o + 6], b[o + 7],
    ])
}

/// Checks if a relative archive entry name attempts Zip-Slip path traversal or uses drive/absolute roots.
pub fn is_unsafe_archive_path(raw: &str) -> bool {
    if raw.is_empty() || raw.contains('\0') {
        return true;
    }
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') || normalized.starts_with("//") {
        return true;
    }
    // Windows drive letter (e.g. C:foo or C:/foo)
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return true;
    }
    for part in normalized.split('/') {
        if part == ".." {
            return true;
        }
    }
    let p = Path::new(&normalized);
    for comp in p.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return true,
            _ => {}
        }
    }
    false
}

/// Returns `(eocd_offset, archive_end_offset)` for a ZIP file (used by X-Ray and parser).
pub fn find_zip_eocd(path: &Path) -> Option<(u64, u64)> {
    let mut f = File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    if size < 22 {
        return None;
    }
    let tail_len = size.min(66 * 1024);
    let base = size - tail_len;
    f.seek(SeekFrom::Start(base)).ok()?;
    let mut tail = vec![0u8; tail_len as usize];
    f.read_exact(&mut tail).ok()?;
    let idx = tail.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    if idx + 22 > tail.len() {
        return None;
    }
    let comment_len = read_u16_le(&tail, idx + 20) as u64;
    let abs_eocd = base + idx as u64;
    let end = (abs_eocd + 22 + comment_len).min(size);
    Some((abs_eocd, end))
}

fn parse_aes_extra(extra: &[u8]) -> Option<(u16, u8, u16)> {
    let mut pos = 0usize;
    while pos + 4 <= extra.len() {
        let id = read_u16_le(extra, pos);
        let sz = read_u16_le(extra, pos + 2) as usize;
        if pos + 4 + sz > extra.len() {
            break;
        }
        if id == 0x9901 && sz >= 7 {
            let body = &extra[pos + 4..pos + 4 + sz];
            let aes_ver = read_u16_le(body, 0);
            let strength = body[4];
            let actual_method = read_u16_le(body, 5);
            return Some((aes_ver, strength, actual_method));
        }
        pos += 4 + sz;
    }
    None
}

fn parse_zip64_extra(
    extra: &[u8],
    usize_32: u32,
    csize_32: u32,
    lhoff_32: u32,
) -> (u64, u64, u64) {
    let mut uncomp = usize_32 as u64;
    let mut comp = csize_32 as u64;
    let mut lhoff = lhoff_32 as u64;
    let mut pos = 0usize;
    while pos + 4 <= extra.len() {
        let id = read_u16_le(extra, pos);
        let sz = read_u16_le(extra, pos + 2) as usize;
        if pos + 4 + sz > extra.len() {
            break;
        }
        if id == 0x0001 {
            let body = &extra[pos + 4..pos + 4 + sz];
            let mut bp = 0usize;
            if usize_32 == u32::MAX && bp + 8 <= body.len() {
                uncomp = read_u64_le(body, bp);
                bp += 8;
            }
            if csize_32 == u32::MAX && bp + 8 <= body.len() {
                comp = read_u64_le(body, bp);
                bp += 8;
            }
            if lhoff_32 == u32::MAX && bp + 8 <= body.len() {
                lhoff = read_u64_le(body, bp);
            }
            break;
        }
        pos += 4 + sz;
    }
    (uncomp, comp, lhoff)
}

pub fn parse_zip_entries(path: &Path) -> Result<Vec<ZipEntryMeta>, CoreError> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let (eocd_off, _) =
        find_zip_eocd(path).ok_or_else(|| CoreError::InvalidConfig("ZIP EOCD not found".into()))?;
    f.seek(SeekFrom::Start(eocd_off))?;
    let mut eocd = [0u8; 22];
    f.read_exact(&mut eocd)?;

    let mut total_entries = read_u16_le(&eocd, 10) as u64;
    let mut cd_size = read_u32_le(&eocd, 12) as u64;
    let mut cd_offset = read_u32_le(&eocd, 16) as u64;

    // Handle ZIP64 EOCD locator if present right before EOCD
    if (cd_offset == u32::MAX as u64 || cd_size == u32::MAX as u64 || total_entries == u16::MAX as u64)
        && eocd_off >= 20
    {
        f.seek(SeekFrom::Start(eocd_off - 20))?;
        let mut loc = [0u8; 20];
        if f.read_exact(&mut loc).is_ok() && &loc[..4] == b"PK\x06\x07" {
            let z64_off = read_u64_le(&loc, 8);
            if z64_off + 56 <= size {
                f.seek(SeekFrom::Start(z64_off))?;
                let mut z64 = [0u8; 56];
                if f.read_exact(&mut z64).is_ok() && &z64[..4] == b"PK\x06\x06" {
                    total_entries = read_u64_le(&z64, 32);
                    cd_size = read_u64_le(&z64, 40);
                    cd_offset = read_u64_le(&z64, 48);
                }
            }
        }
    }

    if cd_size > 128 * 1024 * 1024 || cd_offset.saturating_add(cd_size) > size {
        return Err(CoreError::InvalidConfig("ZIP central directory invalid".into()));
    }
    f.seek(SeekFrom::Start(cd_offset))?;
    let mut cd = vec![0u8; cd_size as usize];
    f.read_exact(&mut cd)?;

    let mut pos = 0usize;
    let mut out = Vec::with_capacity((total_entries as usize).min(4096));
    while pos + 46 <= cd.len() && out.len() < MAX_FILE_COUNT {
        if &cd[pos..pos + 4] != b"PK\x01\x02" {
            break;
        }
        let ver_made = read_u16_le(&cd, pos + 4);
        let flags = read_u16_le(&cd, pos + 8);
        let method = read_u16_le(&cd, pos + 10);
        let dos_time = read_u16_le(&cd, pos + 12);
        let crc32 = read_u32_le(&cd, pos + 16);
        let csize_32 = read_u32_le(&cd, pos + 20);
        let usize_32 = read_u32_le(&cd, pos + 24);
        let name_len = read_u16_le(&cd, pos + 28) as usize;
        let extra_len = read_u16_le(&cd, pos + 30) as usize;
        let comment_len = read_u16_le(&cd, pos + 32) as usize;
        let ext_attr = read_u32_le(&cd, pos + 38);
        let lhoff_32 = read_u32_le(&cd, pos + 42);
        let end = pos + 46 + name_len + extra_len + comment_len;
        if end > cd.len() {
            break;
        }
        let name_bytes = &cd[pos + 46..pos + 46 + name_len];
        let extra = &cd[pos + 46 + name_len..pos + 46 + name_len + extra_len];
        let utf8_flag = (flags & (1 << 11)) != 0;
        let name = decode_zip_filename(name_bytes, utf8_flag);
        let (uncompressed_size, compressed_size, local_header_offset) =
            parse_zip64_extra(extra, usize_32, csize_32, lhoff_32);
        let (aes_version, aes_strength, aes_actual_method) =
            parse_aes_extra(extra).unwrap_or((0, 0, method));
        let is_dir = name.ends_with('/') || name.ends_with('\\');
        let unix_mode = (ext_attr >> 16) as u16;
        let made_by_unix = (ver_made >> 8) == 3;
        let is_symlink = made_by_unix && (unix_mode & 0xF000) == 0xA000;
        let is_zip_slip = is_unsafe_archive_path(&name);

        out.push(ZipEntryMeta {
            name,
            is_dir,
            is_symlink,
            is_zip_slip,
            encrypted: (flags & 0x1) != 0,
            flags,
            method,
            dos_time,
            crc32,
            compressed_size,
            uncompressed_size,
            local_header_offset,
            aes_strength,
            aes_version,
            aes_actual_method,
        });
        pos = end;
    }
    Ok(out)
}

fn read_local_data_offset(f: &mut File, lhoff: u64) -> Result<(u64, u16, u16, Vec<u8>), CoreError> {
    f.seek(SeekFrom::Start(lhoff))?;
    let mut lh = [0u8; 30];
    f.read_exact(&mut lh)?;
    if &lh[..4] != b"PK\x03\x04" {
        return Err(CoreError::InvalidConfig("bad ZIP local header signature".into()));
    }
    let flags = read_u16_le(&lh, 6);
    let method = read_u16_le(&lh, 8);
    let nlen = read_u16_le(&lh, 26) as usize;
    let elen = read_u16_le(&lh, 28) as usize;
    f.seek(SeekFrom::Current(nlen as i64))?;
    let mut extra = vec![0u8; elen];
    if elen > 0 {
        f.read_exact(&mut extra)?;
    }
    let data_off = lhoff + 30 + nlen as u64 + elen as u64;
    Ok((data_off, flags, method, extra))
}

struct ProbeItem {
    meta: ZipEntryMeta,
    zipcrypto_hdr: [u8; 12],
    aes_salt: Vec<u8>,
    aes_verify: [u8; 2],
    /// Optional small encrypted stream sample for ZipCrypto false-positive elimination.
    sample_data: Vec<u8>,
    is_full_sample: bool,
}

fn matches_probe_header(item: &ProbeItem, pw: &[u8], prf: &CngHmacSha1) -> bool {
    if item.meta.aes_strength != 0 {
        let key_len = match aes_key_len(item.meta.aes_strength) {
            Some(v) => v,
            None => return false,
        };
        let derived = match prf.derive_pbkdf2(pw, &item.aes_salt, 1000, 2 * key_len + 2) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let n = derived.len();
        return derived[n - 2] == item.aes_verify[0] && derived[n - 1] == item.aes_verify[1];
    }
    let mut zc = ZipCrypto::new(pw);
    let mut hdr = item.zipcrypto_hdr;
    zc.decrypt_in_place(&mut hdr);
    let expected = if (item.meta.flags & 0x8) != 0 {
        ((item.meta.dos_time >> 8) & 0xFF) as u8
    } else {
        ((item.meta.crc32 >> 24) & 0xFF) as u8
    };
    hdr[11] == expected
}

/// Deep check for ZipCrypto candidates to eliminate the 1/256 header false positive rate.
fn verify_zipcrypto_deep(item: &ProbeItem, pw: &[u8]) -> bool {
    if item.meta.aes_strength != 0 || item.sample_data.is_empty() {
        return true;
    }
    let mut zc = ZipCrypto::new(pw);
    let mut hdr = item.zipcrypto_hdr;
    zc.decrypt_in_place(&mut hdr);
    let mut body = item.sample_data.clone();
    zc.decrypt_in_place(&mut body);
    match item.meta.method {
        0 => {
            if item.is_full_sample && (item.meta.flags & 0x8) == 0 {
                crc32_ieee(&body) == item.meta.crc32
            } else {
                true
            }
        }
        8 => {
            let mut dec = DeflateDecoder::new(Cursor::new(&body));
            if item.is_full_sample {
                let mut out = Vec::with_capacity((item.meta.uncompressed_size as usize).min(2 * 1024 * 1024));
                if dec.read_to_end(&mut out).is_err() {
                    return false;
                }
                if (item.meta.flags & 0x8) == 0 {
                    crc32_ieee(&out) == item.meta.crc32
                } else {
                    true
                }
            } else {
                let mut probe = [0u8; 4096];
                dec.read(&mut probe).is_ok()
            }
        }
        _ => true,
    }
}

/// Multi-core in-memory ZIP password verification (ZipCrypto + WinZip-AES 128/192/256).
pub fn probe_zip_password_parallel(
    path: &Path,
    candidates: &[String],
    cancel: &AtomicBool,
) -> Result<ZipProbeResult, CoreError> {
    let entries = parse_zip_entries(path)?;
    let encrypted: Vec<&ZipEntryMeta> = entries
        .iter()
        .filter(|e| e.encrypted && !e.is_dir)
        .take(8)
        .collect();
    if encrypted.is_empty() {
        return Ok(ZipProbeResult::NotEncrypted);
    }

    let mut f = File::open(path)?;
    let mut items = Vec::with_capacity(encrypted.len());
    for (idx, meta) in encrypted.iter().enumerate() {
        let (data_off, lflags, lmethod, lextra) =
            read_local_data_offset(&mut f, meta.local_header_offset)?;
        let mut m = (*meta).clone();
        m.flags = lflags;
        m.method = lmethod;
        if let Some((ver, strength, act)) = parse_aes_extra(&lextra) {
            m.aes_version = ver;
            m.aes_strength = strength;
            m.aes_actual_method = act;
        }
        f.seek(SeekFrom::Start(data_off))?;
        if m.aes_strength != 0 {
            let slen = aes_salt_len(m.aes_strength)
                .ok_or_else(|| CoreError::InvalidConfig("invalid WinZip AES strength".into()))?;
            let mut salt = vec![0u8; slen];
            let mut verify = [0u8; 2];
            f.read_exact(&mut salt)?;
            f.read_exact(&mut verify)?;
            items.push(ProbeItem {
                meta: m,
                zipcrypto_hdr: [0u8; 12],
                aes_salt: salt,
                aes_verify: verify,
                sample_data: Vec::new(),
                is_full_sample: false,
            });
        } else {
            let mut hdr = [0u8; 12];
            f.read_exact(&mut hdr)?;
            let mut sample_data = Vec::new();
            let mut is_full_sample = false;
            if idx == 0 && m.compressed_size > 12 {
                let body_len = m.compressed_size - 12;
                let max_full = 1024 * 1024u64;
                let read_len = body_len.min(max_full) as usize;
                sample_data.resize(read_len, 0);
                if f.read_exact(&mut sample_data).is_ok() {
                    is_full_sample = body_len <= max_full;
                } else {
                    sample_data.clear();
                }
            }
            items.push(ProbeItem {
                meta: m,
                zipcrypto_hdr: hdr,
                aes_salt: Vec::new(),
                aes_verify: [0u8; 2],
                sample_data,
                is_full_sample,
            });
        }
    }

    let check_candidate = |pw: &str, prf: &CngHmacSha1| -> bool {
        let raw = pw.as_bytes();
        if !items.iter().all(|it| matches_probe_header(it, raw, prf)) {
            return false;
        }
        verify_zipcrypto_deep(&items[0], raw)
    };

    // Always try empty password first
    if let Ok(prf) = CngHmacSha1::new() {
        if check_candidate("", &prf) {
            return Ok(ZipProbeResult::Matched(String::new()));
        }
    }

    if candidates.is_empty() {
        return Ok(ZipProbeResult::NotFound);
    }

    let hit = AtomicIsize::new(-1);
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(16)
        .min(candidates.len());

    std::thread::scope(|s| {
        for t in 0..workers {
            let hit_ref = &hit;
            let items_ref = &items;
            s.spawn(move || {
                let prf = match CngHmacSha1::new() {
                    Ok(p) => p,
                    Err(_) => return,
                };
                let mut i = t;
                while i < candidates.len() {
                    if cancel.load(Ordering::Relaxed) || hit_ref.load(Ordering::Relaxed) >= 0 {
                        return;
                    }
                    let raw = candidates[i].as_bytes();
                    if items_ref.iter().all(|it| matches_probe_header(it, raw, &prf))
                        && verify_zipcrypto_deep(&items_ref[0], raw)
                    {
                        let _ = hit_ref.compare_exchange(
                            -1,
                            i as isize,
                            Ordering::SeqCst,
                            Ordering::Relaxed,
                        );
                        return;
                    }
                    i += workers;
                }
            });
        }
    });

    let found = hit.load(Ordering::Relaxed);
    if found >= 0 {
        Ok(ZipProbeResult::Matched(candidates[found as usize].clone()))
    } else {
        Ok(ZipProbeResult::NotFound)
    }
}

/// Validates and joins a safe archive entry path inside `root`.
fn safe_join_inside(root: &Path, raw_name: &str) -> Option<PathBuf> {
    if is_unsafe_archive_path(raw_name) {
        return None;
    }
    let normalized = raw_name.replace('\\', "/");
    let mut out = root.to_path_buf();
    let mut depth = 0usize;
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        out.push(part);
        depth += 1;
    }
    if depth == 0 {
        return None;
    }
    Some(out)
}

pub(super) fn norm_member_rel_key(raw: &str) -> String {
    let mut parts = Vec::new();
    for part in raw.replace('/', "\\").split('\\') {
        let trimmed = part.trim_end_matches(['.', ' ']);
        if trimmed.is_empty() || trimmed == "." {
            continue;
        }
        parts.push(trimmed.to_lowercase());
    }
    parts.join("\\")
}

fn split_member_stem_and_ext(name: &str) -> (String, String) {
    let clean = name.trim_end_matches(['.', ' ']);
    for compound in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if clean.len() > compound.len() {
            let cut = clean.len() - compound.len();
            if clean.is_char_boundary(cut) && clean[cut..].eq_ignore_ascii_case(compound) {
                return (clean[..cut].to_string(), clean[cut..].to_string());
            }
        }
    }
    let p = Path::new(clean);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .trim_end_matches(['.', ' ']);
    let stem = if stem.is_empty() { "file" } else { stem };
    match p.extension().and_then(|s| s.to_str()) {
        Some(ext) if !ext.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (stem.to_string(), String::new()),
    }
}

fn unique_member_path(
    target: &Path,
    stage_dir: &Path,
    reserved_keys: &mut HashSet<String>,
) -> Result<(PathBuf, String), CoreError> {
    let parent = target.parent().unwrap_or(stage_dir);
    let fname = target.file_name().and_then(|s| s.to_str()).unwrap_or("file");
    let (base, ext) = split_member_stem_and_ext(fname);
    for n in 2..=99_999u32 {
        let cand = parent.join(format!("{base}_{n}{ext}"));
        let rel_str = cand
            .strip_prefix(stage_dir)
            .unwrap_or(&cand)
            .to_string_lossy()
            .into_owned();
        let ck = norm_member_rel_key(&rel_str);
        if !reserved_keys.contains(&ck) && !cand.exists() {
            reserved_keys.insert(ck);
            return Ok((cand, rel_str));
        }
    }
    Err(CoreError::InvalidConfig(format!(
        "无法为压缩包内重名成员分配唯一文件名：{}",
        target.display()
    )))
}

/// Counts case-insensitive duplicate non-directory members in a ZIP archive and checks
/// whether all valid entries can be extracted by the pure-Rust `BuiltinZip` engine.
pub fn analyze_zip_duplicates(path: &Path) -> (usize, bool) {
    let Ok(entries) = parse_zip_entries(path) else {
        return (0, false);
    };
    let mut seen = HashSet::new();
    let mut dups = 0usize;
    let mut builtin_ok = true;
    for entry in &entries {
        if entry.is_dir {
            continue;
        }
        if entry.is_symlink || entry.is_zip_slip {
            continue;
        }
        let key = norm_member_rel_key(&entry.name);
        if !key.is_empty() && !seen.insert(key) {
            dups += 1;
        }
        let actual_method = if entry.aes_strength != 0 {
            if aes_key_len(entry.aes_strength).is_none()
                || aes_salt_len(entry.aes_strength).is_none()
            {
                builtin_ok = false;
            }
            entry.aes_actual_method
        } else {
            entry.method
        };
        if actual_method != 0 && actual_method != 8 {
            builtin_ok = false;
        }
    }
    (dups, builtin_ok)
}

/// Pure-Rust fallback ZIP extractor supporting Store, Deflate, ZipCrypto, and WinZip AES-128/192/256.
/// Strictly blocks Zip-Slip entries and symlinks, and enforces compression bomb guards.
pub fn extract_zip_builtin(
    path: &Path,
    stage_dir: &Path,
    password: &str,
    cancel: &AtomicBool,
) -> Result<BuiltinZipReport, CoreError> {
    extract_zip_builtin_with_policy(path, stage_dir, password, ConflictPolicy::Overwrite, cancel)
}

/// Pure-Rust ZIP extractor honoring archive-internal duplicate handling for `Overwrite`, `Skip`, and `Rename`.
pub fn extract_zip_builtin_with_policy(
    path: &Path,
    stage_dir: &Path,
    password: &str,
    policy: ConflictPolicy,
    cancel: &AtomicBool,
) -> Result<BuiltinZipReport, CoreError> {
    fs::create_dir_all(stage_dir)?;
    let archive_size = fs::metadata(path)?.len().max(1);
    let entries = parse_zip_entries(path)?;
    let mut f = File::open(path)?;
    let mut report = BuiltinZipReport::default();
    let pw = password.as_bytes();
    let prf = if entries.iter().any(|e| e.encrypted && e.aes_strength != 0) {
        Some(CngHmacSha1::new()?)
    } else {
        None
    };

    // Pre-scan all valid non-dir members so Rename never collides with later explicit names.
    let mut reserved_keys: HashSet<String> = HashSet::new();
    for entry in &entries {
        if entry.is_dir || entry.is_symlink || entry.is_zip_slip {
            continue;
        }
        if let Some(target) = safe_join_inside(stage_dir, &entry.name) {
            let rel = target.strip_prefix(stage_dir).unwrap_or(&target);
            let key = norm_member_rel_key(&rel.to_string_lossy());
            if !key.is_empty() {
                reserved_keys.insert(key);
            }
        }
    }
    let mut written_keys: HashSet<String> = HashSet::new();

    for entry in &entries {
        if cancel.load(Ordering::Relaxed) {
            return Err(CoreError::InvalidConfig("用户已取消任务".into()));
        }
        if entry.is_symlink || entry.is_zip_slip {
            report.blocked_entries += 1;
            report.blocked_names.push(entry.name.clone());
            continue;
        }
        let orig_target = match safe_join_inside(stage_dir, &entry.name) {
            Some(p) => p,
            None => {
                report.blocked_entries += 1;
                report.blocked_names.push(entry.name.clone());
                continue;
            }
        };
        if entry.is_dir {
            fs::create_dir_all(&orig_target)?;
            continue;
        }
        if report.files_extracted >= MAX_FILE_COUNT {
            return Err(CoreError::InvalidConfig("压缩包文件数量超过安全上限".into()));
        }

        let rel = orig_target.strip_prefix(stage_dir).unwrap_or(&orig_target);
        let key = norm_member_rel_key(&rel.to_string_lossy());
        let is_dup = !key.is_empty() && !written_keys.insert(key.clone());
        let target = if is_dup {
            report.internal_duplicate_names += 1;
            match policy {
                ConflictPolicy::Skip => {
                    report.skipped_conflicts += 1;
                    report.duplicate_logs.push(format!(
                        "归档内存在重名成员，已跳过重复项：{}",
                        entry.name
                    ));
                    continue;
                }
                ConflictPolicy::Rename => {
                    let (renamed_path, rel_renamed) =
                        unique_member_path(&orig_target, stage_dir, &mut reserved_keys)?;
                    let rk = norm_member_rel_key(&rel_renamed);
                    written_keys.insert(rk);
                    report.duplicate_logs.push(format!(
                        "归档内存在重名成员，已重命名保留：{} -> {}",
                        entry.name, rel_renamed
                    ));
                    renamed_path
                }
                ConflictPolicy::Overwrite => {
                    report.duplicate_logs.push(format!(
                        "检测到归档内存在重名成员（{}），已按覆盖策略保留后者，并禁止自动删除源压缩包",
                        entry.name
                    ));
                    orig_target.clone()
                }
            }
        } else {
            orig_target.clone()
        };

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }

        let (data_off, lflags, lmethod, lextra) =
            read_local_data_offset(&mut f, entry.local_header_offset)?;
        let (aes_ver, aes_strength, aes_actual_method) =
            parse_aes_extra(&lextra).unwrap_or((entry.aes_version, entry.aes_strength, entry.aes_actual_method));
        let is_encrypted = (lflags & 0x1) != 0 || entry.encrypted;
        let actual_method = if aes_strength != 0 { aes_actual_method } else { lmethod };

        f.seek(SeekFrom::Start(data_off))?;
        let mut raw_comp = vec![0u8; entry.compressed_size as usize];
        if entry.compressed_size > 0 {
            f.read_exact(&mut raw_comp)?;
        }

        let payload_bytes = if is_encrypted && aes_strength != 0 {
            let key_len = aes_key_len(aes_strength)
                .ok_or_else(|| CoreError::InvalidConfig("unsupported WinZip AES strength".into()))?;
            let salt_len = aes_salt_len(aes_strength)
                .ok_or_else(|| CoreError::InvalidConfig("unsupported WinZip AES salt".into()))?;
            if raw_comp.len() < salt_len + 2 + 10 {
                return Err(CoreError::InvalidConfig("WinZip AES entry truncated".into()));
            }
            let salt = &raw_comp[..salt_len];
            let verify = &raw_comp[salt_len..salt_len + 2];
            let ct_end = raw_comp.len() - 10;
            let ct_slice = &raw_comp[salt_len + 2..ct_end];
            let expected_mac = &raw_comp[ct_end..];
            let derived = prf
                .as_ref()
                .ok_or_else(|| CoreError::InvalidConfig("CNG handle missing".into()))?
                .derive_pbkdf2(pw, salt, 1000, 2 * key_len + 2)?;
            if !ct_eq(&derived[2 * key_len..2 * key_len + 2], verify) {
                return Err(CoreError::InvalidConfig("wrong password".into()));
            }
            let enc_key = &derived[..key_len];
            let hmac_key = &derived[key_len..2 * key_len];
            let mac = StreamingHmacSha1::new(hmac_key)?;
            mac.update(ct_slice)?;
            let actual_mac = mac.finish()?;
            if !ct_eq(&actual_mac[..10], expected_mac) {
                return Err(CoreError::InvalidConfig("WinZip AES HMAC 校验失败".into()));
            }
            let mut dec = ct_slice.to_vec();
            let mut ctr = WinZipAesCtr::new(enc_key)?;
            ctr.apply(&mut dec)?;
            dec
        } else if is_encrypted {
            if raw_comp.len() < 12 {
                return Err(CoreError::InvalidConfig("ZipCrypto entry truncated".into()));
            }
            let mut zc = ZipCrypto::new(pw);
            let mut hdr = [0u8; 12];
            hdr.copy_from_slice(&raw_comp[..12]);
            zc.decrypt_in_place(&mut hdr);
            let expected = if (lflags & 0x8) != 0 {
                ((entry.dos_time >> 8) & 0xFF) as u8
            } else {
                ((entry.crc32 >> 24) & 0xFF) as u8
            };
            if hdr[11] != expected {
                return Err(CoreError::InvalidConfig("wrong password".into()));
            }
            let mut dec = raw_comp[12..].to_vec();
            zc.decrypt_in_place(&mut dec);
            dec
        } else {
            raw_comp
        };

        let is_collision_err = |e: &std::io::Error, path: &Path| {
            e.kind() == std::io::ErrorKind::AlreadyExists
                || (e.kind() == std::io::ErrorKind::PermissionDenied && path.is_dir())
        };
        let mut actual_target = target;
        let already_counted_dup = is_dup;
        let mut dst = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&actual_target)
        {
            Ok(file) => file,
            Err(e) if is_collision_err(&e, &actual_target) => {
                if !already_counted_dup {
                    report.internal_duplicate_names += 1;
                }
                match policy {
                    ConflictPolicy::Skip => {
                        report.skipped_conflicts += 1;
                        report.duplicate_logs.push(format!(
                            "归档内存在文件系统重名成员，已跳过重复项：{}",
                            entry.name
                        ));
                        continue;
                    }
                    ConflictPolicy::Rename => {
                        let mut opened = None;
                        for _attempt in 0..64 {
                            let (renamed_path, rel_renamed) =
                                unique_member_path(&orig_target, stage_dir, &mut reserved_keys)?;
                            if let Some(parent) = renamed_path.parent() {
                                fs::create_dir_all(parent)?;
                            }
                            match OpenOptions::new()
                                .write(true)
                                .create_new(true)
                                .open(&renamed_path)
                            {
                                Ok(file) => {
                                    let rk = norm_member_rel_key(&rel_renamed);
                                    written_keys.insert(rk);
                                    report.duplicate_logs.push(format!(
                                        "归档内存在文件系统重名成员，已重命名保留：{} -> {}",
                                        entry.name, rel_renamed
                                    ));
                                    actual_target = renamed_path;
                                    opened = Some(file);
                                    break;
                                }
                                Err(re) if is_collision_err(&re, &renamed_path) => {
                                    continue;
                                }
                                Err(re) => return Err(re.into()),
                            }
                        }
                        match opened {
                            Some(file) => file,
                            None => {
                                return Err(CoreError::InvalidConfig(format!(
                                    "无法为文件系统重名成员分配唯一文件名：{}",
                                    entry.name
                                )));
                            }
                        }
                    }
                    ConflictPolicy::Overwrite => {
                        if actual_target.is_dir() {
                            return Err(CoreError::InvalidConfig(format!(
                                "归档成员与现有目录同名，无法覆盖：{}",
                                entry.name
                            )));
                        }
                        if !already_counted_dup {
                            report.duplicate_logs.push(format!(
                                "检测到归档内存在文件系统重名成员（{}），已按覆盖策略保留后者，并禁止自动删除源压缩包",
                                entry.name
                            ));
                        }
                        File::create(&actual_target)?
                    }
                }
            }
            Err(e) => return Err(e.into()),
        };
        let mut written = 0u64;
        let mut crc_state = 0xFFFF_FFFFu32;
        match actual_method {
            0 => {
                dst.write_all(&payload_bytes)?;
                written = payload_bytes.len() as u64;
                crc_state = crate::unpacker::crypto::crc32_update(crc_state, &payload_bytes);
            }
            8 => {
                let mut decoder = DeflateDecoder::new(Cursor::new(&payload_bytes));
                let mut buf = [0u8; 64 * 1024];
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(CoreError::InvalidConfig("用户已取消任务".into()));
                    }
                    let n = decoder.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    written = written.saturating_add(n as u64);
                    let total_so_far = report.bytes_extracted.saturating_add(written);
                    if total_so_far > MAX_TOTAL_BYTES
                        || (total_so_far > 256 * 1024 * 1024
                            && total_so_far / archive_size > 200)
                    {
                        return Err(CoreError::InvalidConfig("检测到疑似压缩炸弹，已中止解压".into()));
                    }
                    dst.write_all(&buf[..n])?;
                    crc_state = crate::unpacker::crypto::crc32_update(crc_state, &buf[..n]);
                }
            }
            other => {
                return Err(CoreError::InvalidConfig(format!(
                    "内置 ZIP 解压器暂不支持压缩算法 #{other}，请安装 7-Zip"
                )));
            }
        }
        dst.flush()?;
        let computed_crc = crc_state ^ 0xFFFF_FFFF;
        // WinZip AE-2 omits CRC-32 (sets it to 0)
        if !(aes_strength != 0 && aes_ver == 2) && entry.crc32 != 0 && computed_crc != entry.crc32 {
            let _ = fs::remove_file(&actual_target);
            return Err(CoreError::InvalidConfig("CRC-32 校验失败（可能密码错误或文件损坏）".into()));
        }
        report.files_extracted += 1;
        report.bytes_extracted = report.bytes_extracted.saturating_add(written);
    }

    Ok(report)
}
