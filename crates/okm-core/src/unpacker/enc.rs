use crate::unpacker::carve::{detect_xor_obfuscation, sniff_archive_magic, xor_restore};
use crate::unpacker::crypto::{
    aes_cbc_decrypt, aes_cbc_encrypt, aes_gcm_decrypt, aes_gcm_encrypt, ct_eq, evp_bytes_to_key,
    hmac_sha256, pbkdf2_hmac_sha256, random_bytes, sha256_digest, StreamingAesCbc,
    StreamingHmacSha256,
};
use crate::CoreError;
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

const MAX_PENC_ITER: u32 = 5_000_000;

#[derive(Debug, Clone)]
pub struct EncDecryptResult {
    pub password_used: String,
    pub scheme: String,
}

fn looks_like_valid_plaintext(pt: &[u8]) -> bool {
    if sniff_archive_magic(pt).is_some() {
        return true;
    }
    if pt.len() >= 16 && pt.iter().all(|&b| matches!(b, b'\t' | b'\r' | b'\n' | 0x20..=0x7E)) {
        return true;
    }
    false
}

fn build_candidates(passwords: &[String], manual_pw: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !manual_pw.is_empty() {
        out.push(manual_pw.to_string());
    }
    for pw in passwords {
        if !out.iter().any(|c| c == pw) {
            out.push(pw.clone());
        }
    }
    out
}

/// Encrypts bytes into PENC v1 (`"PENC" | ver:u8=1 | kdf:u8=1 | iter:u32le | salt[16] | nonce[12] | ct | tag[16]`).
pub fn encrypt_penc_v1(plaintext: &[u8], password: &str, iterations: u32) -> Result<Vec<u8>, CoreError> {
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    random_bytes(&mut salt)?;
    random_bytes(&mut nonce)?;
    let key = pbkdf2_hmac_sha256(password.as_bytes(), &salt, iterations as u64, 32)?;
    let mut header = Vec::with_capacity(38);
    header.extend_from_slice(b"PENC");
    header.push(1); // version
    header.push(1); // kdf = PBKDF2-SHA256
    header.extend_from_slice(&iterations.to_le_bytes());
    header.extend_from_slice(&salt);
    header.extend_from_slice(&nonce);
    let (ct, tag) = aes_gcm_encrypt(&key, &nonce, &header, plaintext)?;
    let mut out = header;
    out.extend_from_slice(&ct);
    out.extend_from_slice(&tag);
    Ok(out)
}

/// Encrypts bytes into OpenSSL `Salted__` PBKDF2-SHA256 + AES-256-CBC format.
pub fn encrypt_openssl_salted_pbkdf2(plaintext: &[u8], password: &str) -> Result<Vec<u8>, CoreError> {
    let mut salt = [0u8; 8];
    random_bytes(&mut salt)?;
    let derived = pbkdf2_hmac_sha256(password.as_bytes(), &salt, 10_000, 48)?;
    let key = &derived[..32];
    let mut iv = [0u8; 16];
    iv.copy_from_slice(&derived[32..48]);
    let ct = aes_cbc_encrypt(key, &iv, plaintext, true)?;
    let mut out = Vec::with_capacity(16 + ct.len());
    out.extend_from_slice(b"Salted__");
    out.extend_from_slice(&salt);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Encrypts bytes into pyAesCrypt-compatible AESCrypt v2 format.
pub fn encrypt_aescrypt_v2(plaintext: &[u8], password: &str) -> Result<Vec<u8>, CoreError> {
    let mut outer_iv = [0u8; 16];
    let mut inner_iv = [0u8; 16];
    let mut inner_key = [0u8; 32];
    random_bytes(&mut outer_iv)?;
    random_bytes(&mut inner_iv)?;
    random_bytes(&mut inner_key)?;

    let dk = aescrypt_kdf(&outer_iv, password);
    let mut iv_key_plain = Vec::with_capacity(48);
    iv_key_plain.extend_from_slice(&inner_iv);
    iv_key_plain.extend_from_slice(&inner_key);
    let enc_iv_key = aes_cbc_encrypt(&dk, &outer_iv, &iv_key_plain, false)?;
    let hmac_outer = hmac_sha256(&dk, &enc_iv_key)?;

    let mod16 = (plaintext.len() % 16) as u8;
    let mut padded = plaintext.to_vec();
    if mod16 != 0 {
        padded.resize(plaintext.len() + (16 - mod16 as usize), 0);
    }
    let ct = if padded.is_empty() {
        Vec::new()
    } else {
        aes_cbc_encrypt(&inner_key, &inner_iv, &padded, false)?
    };
    let hmac_data = hmac_sha256(&inner_key, &ct)?;

    let mut out = Vec::new();
    out.extend_from_slice(b"AES\x02\x00\x00\x00");
    out.extend_from_slice(&outer_iv);
    out.extend_from_slice(&enc_iv_key);
    out.extend_from_slice(&hmac_outer);
    out.extend_from_slice(&ct);
    out.push(mod16);
    out.extend_from_slice(&hmac_data);
    Ok(out)
}

/// Encrypts bytes into Fernet token format using `SHA256(password)` (split 16B sign + 16B enc).
pub fn encrypt_fernet(plaintext: &[u8], password: &str) -> Result<Vec<u8>, CoreError> {
    let key32 = sha256_digest(password.as_bytes());
    let sign_key = &key32[..16];
    let enc_key = &key32[16..32];
    let mut iv = [0u8; 16];
    random_bytes(&mut iv)?;
    let ct = aes_cbc_encrypt(enc_key, &iv, plaintext, true)?;
    let mut body = Vec::with_capacity(1 + 8 + 16 + ct.len() + 32);
    body.push(0x80);
    body.extend_from_slice(&1_700_000_000u64.to_be_bytes());
    body.extend_from_slice(&iv);
    body.extend_from_slice(&ct);
    let mac = hmac_sha256(sign_key, &body)?;
    body.extend_from_slice(&mac);
    Ok(URL_SAFE.encode(body).into_bytes())
}

fn aescrypt_kdf(iv: &[u8; 16], password: &str) -> [u8; 32] {
    let mut key = [0u8; 32];
    key[..16].copy_from_slice(iv);
    let pw_utf16le: Vec<u8> = password
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    for _ in 0..8192 {
        let mut buf = Vec::with_capacity(32 + pw_utf16le.len());
        buf.extend_from_slice(&key);
        buf.extend_from_slice(&pw_utf16le);
        key = sha256_digest(&buf);
    }
    key
}

fn decrypt_penc(
    src_path: &Path,
    out_path: &Path,
    candidates: &[String],
    cancel: &AtomicBool,
) -> Result<EncDecryptResult, CoreError> {
    let data = fs::read(src_path)?;
    if data.len() < 38 + 16 || &data[..4] != b"PENC" {
        return Err(CoreError::InvalidConfig("无效的 PENC 容器格式".into()));
    }
    let ver = data[4];
    let kdf = data[5];
    let iter = u32::from_le_bytes([data[6], data[7], data[8], data[9]]);
    if ver != 1 || kdf != 1 || iter == 0 || iter > MAX_PENC_ITER {
        return Err(CoreError::InvalidConfig("不支持的 PENC 版本或迭代参数".into()));
    }
    let header = &data[..38];
    let salt = &data[10..26];
    let nonce = &data[26..38];
    let ct = &data[38..data.len() - 16];
    let mut tag = [0u8; 16];
    tag.copy_from_slice(&data[data.len() - 16..]);

    let hit = AtomicIsize::new(-1);
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(8)
        .min(candidates.len().max(1));

    let decrypted: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);
    std::thread::scope(|s| {
        for t in 0..workers {
            let hit_ref = &hit;
            let dec_ref = &decrypted;
            s.spawn(move || {
                let mut idx = t;
                while idx < candidates.len() {
                    if cancel.load(Ordering::Relaxed) || hit_ref.load(Ordering::Relaxed) >= 0 {
                        return;
                    }
                    let pw = &candidates[idx];
                    if let Ok(key) = pbkdf2_hmac_sha256(pw.as_bytes(), salt, iter as u64, 32) {
                        if let Ok(pt) = aes_gcm_decrypt(&key, nonce, header, ct, &tag) {
                            if hit_ref
                                .compare_exchange(-1, idx as isize, Ordering::SeqCst, Ordering::Relaxed)
                                .is_ok()
                            {
                                if let Ok(mut g) = dec_ref.lock() {
                                    *g = Some(pt);
                                }
                                return;
                            }
                        }
                    }
                    idx += workers;
                }
            });
        }
    });

    if cancel.load(Ordering::Relaxed) {
        return Err(CoreError::InvalidConfig("用户已取消任务".into()));
    }
    let idx = hit.load(Ordering::Relaxed);
    if idx < 0 {
        return Err(CoreError::InvalidConfig("NEED_PASSWORD:PENC 加密容器".into()));
    }
    let pt = decrypted
        .into_inner()
        .ok()
        .flatten()
        .ok_or_else(|| CoreError::InvalidConfig("PENC 解密内部错误".into()))?;
    fs::write(out_path, &pt)?;
    Ok(EncDecryptResult {
        password_used: candidates[idx as usize].clone(),
        scheme: "PENC v1 (AES-256-GCM)".into(),
    })
}

#[derive(Clone, Copy)]
enum OpenSslProfile {
    Pbkdf2Sha256Aes256,
    EvpSha256Aes256,
    EvpMd5Aes256,
    Pbkdf2Sha256Aes128,
    EvpMd5Aes128,
}

impl OpenSslProfile {
    fn label(self) -> &'static str {
        match self {
            Self::Pbkdf2Sha256Aes256 => "OpenSSL (PBKDF2-SHA256 + AES-256-CBC)",
            Self::EvpSha256Aes256 => "OpenSSL (EVP-SHA256 + AES-256-CBC)",
            Self::EvpMd5Aes256 => "OpenSSL (EVP-MD5 + AES-256-CBC)",
            Self::Pbkdf2Sha256Aes128 => "OpenSSL (PBKDF2-SHA256 + AES-128-CBC)",
            Self::EvpMd5Aes128 => "OpenSSL (EVP-MD5 + AES-128-CBC)",
        }
    }

    fn derive(self, pw: &[u8], salt: &[u8]) -> Result<(Vec<u8>, [u8; 16]), CoreError> {
        let (key, iv_vec) = match self {
            Self::Pbkdf2Sha256Aes256 => {
                let d = pbkdf2_hmac_sha256(pw, salt, 10_000, 48)?;
                (d[..32].to_vec(), d[32..48].to_vec())
            }
            Self::EvpSha256Aes256 => evp_bytes_to_key(pw, salt, 32, 16, true)?,
            Self::EvpMd5Aes256 => evp_bytes_to_key(pw, salt, 32, 16, false)?,
            Self::Pbkdf2Sha256Aes128 => {
                let d = pbkdf2_hmac_sha256(pw, salt, 10_000, 32)?;
                (d[..16].to_vec(), d[16..32].to_vec())
            }
            Self::EvpMd5Aes128 => evp_bytes_to_key(pw, salt, 16, 16, false)?,
        };
        let mut iv = [0u8; 16];
        iv.copy_from_slice(&iv_vec);
        Ok((key, iv))
    }
}

fn decrypt_openssl(
    src_path: &Path,
    out_path: &Path,
    candidates: &[String],
    cancel: &AtomicBool,
) -> Result<EncDecryptResult, CoreError> {
    let data = fs::read(src_path)?;
    if data.len() < 32 || &data[..8] != b"Salted__" || (data.len() - 16) % 16 != 0 {
        return Err(CoreError::InvalidConfig("无效的 OpenSSL Salted__ 加密文件".into()));
    }
    let salt = &data[8..16];
    let ct = &data[16..];
    let profiles = [
        OpenSslProfile::Pbkdf2Sha256Aes256,
        OpenSslProfile::EvpSha256Aes256,
        OpenSslProfile::EvpMd5Aes256,
        OpenSslProfile::Pbkdf2Sha256Aes128,
        OpenSslProfile::EvpMd5Aes128,
    ];

    let hit = AtomicIsize::new(-1);
    let result_slot: std::sync::Mutex<Option<(String, OpenSslProfile, Vec<u8>)>> =
        std::sync::Mutex::new(None);
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(8)
        .min(candidates.len().max(1));

    let head_len = ct.len().min(32);
    std::thread::scope(|s| {
        for t in 0..workers {
            let hit_ref = &hit;
            let res_ref = &result_slot;
            s.spawn(move || {
                let mut idx = t;
                while idx < candidates.len() {
                    if cancel.load(Ordering::Relaxed) || hit_ref.load(Ordering::Relaxed) >= 0 {
                        return;
                    }
                    let pw = &candidates[idx];
                    for &prof in &profiles {
                        if let Ok((key, iv)) = prof.derive(pw.as_bytes(), salt) {
                            // Fast check on first 16-32 bytes before decrypting full file
                            if let Ok(head_pt) = aes_cbc_decrypt(&key, &iv, &ct[..head_len], false) {
                                if looks_like_valid_plaintext(&head_pt) || ct.len() <= 32 {
                                    if let Ok(full_pt) = aes_cbc_decrypt(&key, &iv, ct, true) {
                                        if sniff_archive_magic(&full_pt).is_some()
                                            || full_pt.iter().all(|&b| {
                                                matches!(b, b'\t' | b'\r' | b'\n' | 0x20..=0x7E)
                                            })
                                        {
                                            if hit_ref
                                                .compare_exchange(
                                                    -1,
                                                    idx as isize,
                                                    Ordering::SeqCst,
                                                    Ordering::Relaxed,
                                                )
                                                .is_ok()
                                            {
                                                if let Ok(mut g) = res_ref.lock() {
                                                    *g = Some((pw.clone(), prof, full_pt));
                                                }
                                                return;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    idx += workers;
                }
            });
        }
    });

    if cancel.load(Ordering::Relaxed) {
        return Err(CoreError::InvalidConfig("用户已取消任务".into()));
    }
    let found = result_slot
        .into_inner()
        .ok()
        .flatten()
        .ok_or_else(|| CoreError::InvalidConfig("NEED_PASSWORD:OpenSSL ENC 加密包".into()))?;
    fs::write(out_path, &found.2)?;
    Ok(EncDecryptResult {
        password_used: found.0,
        scheme: found.1.label().into(),
    })
}

fn decrypt_aescrypt(
    src_path: &Path,
    out_path: &Path,
    candidates: &[String],
    cancel: &AtomicBool,
) -> Result<EncDecryptResult, CoreError> {
    let mut f = File::open(src_path)?;
    let size = f.metadata()?.len();
    if size < 136 {
        return Err(CoreError::InvalidConfig("无效的 AESCrypt v2 文件".into()));
    }
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic)?;
    if &magic != b"AES\x02" {
        return Err(CoreError::InvalidConfig("不支持的 AESCrypt 版本".into()));
    }
    let mut reserved = [0u8; 1];
    f.read_exact(&mut reserved)?;
    // Skip extension tags (u16be len + bytes) until len == 0
    let mut cur = 5u64;
    loop {
        let mut lb = [0u8; 2];
        f.read_exact(&mut lb)?;
        cur += 2;
        let ext_len = u16::from_be_bytes(lb) as u64;
        if ext_len == 0 {
            break;
        }
        cur = cur.saturating_add(ext_len);
        if cur + 129 > size {
            return Err(CoreError::InvalidConfig("AESCrypt 扩展头损坏".into()));
        }
        f.seek(SeekFrom::Start(cur))?;
    }
    let mut outer_iv = [0u8; 16];
    let mut enc_iv_key = [0u8; 48];
    let mut hmac_outer = [0u8; 32];
    f.read_exact(&mut outer_iv)?;
    f.read_exact(&mut enc_iv_key)?;
    f.read_exact(&mut hmac_outer)?;
    let data_start = cur + 16 + 48 + 32;
    let tail_len = 33u64; // mod16 (1) + hmac_data (32)
    if size < data_start + tail_len {
        return Err(CoreError::InvalidConfig("AESCrypt 数据段过短".into()));
    }
    let ct_len = size - data_start - tail_len;
    if ct_len % 16 != 0 {
        return Err(CoreError::InvalidConfig("AESCrypt 密文未按 16 字节对齐".into()));
    }

    let hit = AtomicIsize::new(-1);
    let key_slot: std::sync::Mutex<Option<(String, [u8; 32], [u8; 16])>> =
        std::sync::Mutex::new(None);
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(8)
        .min(candidates.len().max(1));

    std::thread::scope(|s| {
        for t in 0..workers {
            let hit_ref = &hit;
            let ks = &key_slot;
            s.spawn(move || {
                let mut idx = t;
                while idx < candidates.len() {
                    if cancel.load(Ordering::Relaxed) || hit_ref.load(Ordering::Relaxed) >= 0 {
                        return;
                    }
                    let pw = &candidates[idx];
                    let dk = aescrypt_kdf(&outer_iv, pw);
                    if let Ok(mac) = hmac_sha256(&dk, &enc_iv_key) {
                        if ct_eq(&mac, &hmac_outer) {
                            if let Ok(plain_iv_key) =
                                aes_cbc_decrypt(&dk, &outer_iv, &enc_iv_key, false)
                            {
                                let mut iv = [0u8; 16];
                                let mut key = [0u8; 32];
                                iv.copy_from_slice(&plain_iv_key[..16]);
                                key.copy_from_slice(&plain_iv_key[16..48]);
                                if hit_ref
                                    .compare_exchange(
                                        -1,
                                        idx as isize,
                                        Ordering::SeqCst,
                                        Ordering::Relaxed,
                                    )
                                    .is_ok()
                                {
                                    if let Ok(mut g) = ks.lock() {
                                        *g = Some((pw.clone(), key, iv));
                                    }
                                    return;
                                }
                            }
                        }
                    }
                    idx += workers;
                }
            });
        }
    });

    if cancel.load(Ordering::Relaxed) {
        return Err(CoreError::InvalidConfig("用户已取消任务".into()));
    }
    let (pw_used, inner_key, inner_iv) = key_slot
        .into_inner()
        .ok()
        .flatten()
        .ok_or_else(|| CoreError::InvalidConfig("NEED_PASSWORD:AESCrypt v2 加密文件".into()))?;

    f.seek(SeekFrom::Start(data_start + ct_len))?;
    let mut mod16_buf = [0u8; 1];
    let mut expected_hmac = [0u8; 32];
    f.read_exact(&mut mod16_buf)?;
    f.read_exact(&mut expected_hmac)?;
    let mod16 = mod16_buf[0] as usize;
    if mod16 >= 16 {
        return Err(CoreError::InvalidConfig("AESCrypt 尾字节 mod16 非法".into()));
    }

    // Verify data HMAC and stream-decrypt
    f.seek(SeekFrom::Start(data_start))?;
    let mac = StreamingHmacSha256::new(&inner_key)?;
    let mut cbc = StreamingAesCbc::new(&inner_key, inner_iv)?;
    let mut dst = File::create(out_path)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut rem = ct_len;
    while rem > 0 {
        if cancel.load(Ordering::Relaxed) {
            drop(dst);
            let _ = fs::remove_file(out_path);
            return Err(CoreError::InvalidConfig("用户已取消任务".into()));
        }
        let want = (rem as usize).min(buf.len());
        f.read_exact(&mut buf[..want])?;
        mac.update(&buf[..want])?;
        let mut pt = cbc.decrypt_blocks(&buf[..want])?;
        rem -= want as u64;
        if rem == 0 && mod16 != 0 {
            let trim = 16 - mod16;
            if pt.len() >= trim {
                pt.truncate(pt.len() - trim);
            }
        }
        dst.write_all(&pt)?;
    }
    dst.flush()?;
    let actual_mac = mac.finish()?;
    if !ct_eq(&actual_mac, &expected_hmac) {
        drop(dst);
        let _ = fs::remove_file(out_path);
        return Err(CoreError::InvalidConfig("AESCrypt HMAC-SHA256 校验失败".into()));
    }
    Ok(EncDecryptResult {
        password_used: pw_used,
        scheme: "AESCrypt v2".into(),
    })
}

fn decrypt_fernet(
    src_path: &Path,
    out_path: &Path,
    candidates: &[String],
    cancel: &AtomicBool,
) -> Result<EncDecryptResult, CoreError> {
    let raw_str = fs::read_to_string(src_path)?;
    let trimmed = raw_str.trim();
    let token = URL_SAFE
        .decode(trimmed)
        .or_else(|_| URL_SAFE_NO_PAD.decode(trimmed))
        .or_else(|_| BASE64_STD.decode(trimmed))
        .map_err(|_| CoreError::InvalidConfig("无效的 Fernet Base64 内容".into()))?;
    if token.len() < 1 + 8 + 16 + 16 + 32 || token[0] != 0x80 {
        return Err(CoreError::InvalidConfig("无效的 Fernet 令牌结构".into()));
    }
    let body = &token[..token.len() - 32];
    let tag = &token[token.len() - 32..];
    let mut iv = [0u8; 16];
    iv.copy_from_slice(&token[9..25]);
    let ct = &token[25..token.len() - 32];

    let hit = AtomicIsize::new(-1);
    let out_slot: std::sync::Mutex<Option<(String, Vec<u8>)>> = std::sync::Mutex::new(None);
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(8)
        .min(candidates.len().max(1));

    std::thread::scope(|s| {
        for t in 0..workers {
            let hit_ref = &hit;
            let slot = &out_slot;
            s.spawn(move || {
                let mut idx = t;
                while idx < candidates.len() {
                    if cancel.load(Ordering::Relaxed) || hit_ref.load(Ordering::Relaxed) >= 0 {
                        return;
                    }
                    let pw = &candidates[idx];
                    // Accept either a raw urlsafe-base64 32-byte Fernet key or SHA256(password)
                    let mut keys = Vec::with_capacity(2);
                    if let Ok(decoded) = URL_SAFE
                        .decode(pw.trim())
                        .or_else(|_| URL_SAFE_NO_PAD.decode(pw.trim()))
                    {
                        if decoded.len() == 32 {
                            let mut k = [0u8; 32];
                            k.copy_from_slice(&decoded);
                            keys.push(k);
                        }
                    }
                    keys.push(sha256_digest(pw.as_bytes()));

                    for k in keys {
                        if let Ok(mac) = hmac_sha256(&k[..16], body) {
                            if ct_eq(&mac, tag) {
                                if let Ok(pt) = aes_cbc_decrypt(&k[16..32], &iv, ct, true) {
                                    if hit_ref
                                        .compare_exchange(
                                            -1,
                                            idx as isize,
                                            Ordering::SeqCst,
                                            Ordering::Relaxed,
                                        )
                                        .is_ok()
                                    {
                                        if let Ok(mut g) = slot.lock() {
                                            *g = Some((pw.clone(), pt));
                                        }
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    idx += workers;
                }
            });
        }
    });

    if cancel.load(Ordering::Relaxed) {
        return Err(CoreError::InvalidConfig("用户已取消任务".into()));
    }
    let (pw_used, pt) = out_slot
        .into_inner()
        .ok()
        .flatten()
        .ok_or_else(|| CoreError::InvalidConfig("NEED_PASSWORD:Fernet 加密文件".into()))?;
    fs::write(out_path, &pt)?;
    Ok(EncDecryptResult {
        password_used: pw_used,
        scheme: "Fernet (AES-128-CBC + HMAC-SHA256)".into(),
    })
}

fn decrypt_xor(
    src_path: &Path,
    out_path: &Path,
    candidates: &[String],
    cancel: &AtomicBool,
) -> Result<EncDecryptResult, CoreError> {
    if let Some(info) = detect_xor_obfuscation(src_path) {
        xor_restore(src_path, &[info.key], out_path, cancel)?;
        let scheme = if info.is_bitwise_not {
            "按位取反 (NOT / XOR 0xFF)".to_string()
        } else {
            format!("单字节 XOR (0x{:02X})", info.key)
        };
        return Ok(EncDecryptResult {
            password_used: String::new(),
            scheme,
        });
    }
    // Repeating-key XOR fallback against manual/dictionary passwords
    let mut f = File::open(src_path)?;
    let mut head = [0u8; 32];
    let n = f.read(&mut head)?;
    if n < 8 {
        return Err(CoreError::InvalidConfig("XOR 文件过短".into()));
    }
    let mut decoded = [0u8; 32];
    for pw in candidates {
        if cancel.load(Ordering::Relaxed) {
            return Err(CoreError::InvalidConfig("用户已取消任务".into()));
        }
        let kb = pw.as_bytes();
        if kb.is_empty() {
            continue;
        }
        for i in 0..n {
            decoded[i] = head[i] ^ kb[i % kb.len()];
        }
        if sniff_archive_magic(&decoded[..n]).is_some() {
            xor_restore(src_path, kb, out_path, cancel)?;
            return Ok(EncDecryptResult {
                password_used: pw.clone(),
                scheme: "重复密钥 XOR".into(),
            });
        }
    }
    Err(CoreError::InvalidConfig("NEED_PASSWORD:XOR 混淆文件".into()))
}

pub fn decrypt_enc_file(
    src_path: &Path,
    kind: &str,
    out_path: &Path,
    passwords: &[String],
    manual_pw: &str,
    cancel: &AtomicBool,
) -> Result<EncDecryptResult, CoreError> {
    let candidates = build_candidates(passwords, manual_pw);
    match kind {
        "penc" => decrypt_penc(src_path, out_path, &candidates, cancel),
        "openssl_enc" => decrypt_openssl(src_path, out_path, &candidates, cancel),
        "aescrypt" => decrypt_aescrypt(src_path, out_path, &candidates, cancel),
        "fernet_enc" => decrypt_fernet(src_path, out_path, &candidates, cancel),
        "xor_obf" => decrypt_xor(src_path, out_path, &candidates, cancel),
        other => Err(CoreError::InvalidConfig(format!("unsupported enc kind: {other}"))),
    }
}
