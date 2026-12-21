use crate::CoreError;
use sha2::{Digest, Sha256};

/// Precomputed IEEE 802.3 CRC-32 lookup table (polynomial 0xEDB88320).
pub const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut j = 0;
        while j < 8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
            j += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

pub fn crc32_ieee(data: &[u8]) -> u32 {
    crc32_update(0xFFFF_FFFF, data) ^ 0xFFFF_FFFF
}

pub fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc = CRC32_TABLE[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc
}

pub fn sha256_digest(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    let out = h.finalize();
    let mut buf = [0u8; 32];
    buf.copy_from_slice(&out);
    buf
}

/// Validates and strips PKCS#7 padding in constant-ish time.
pub fn pkcs7_unpad(data: &[u8]) -> Option<&[u8]> {
    if data.is_empty() || data.len() % 16 != 0 {
        return None;
    }
    let pad = *data.last()? as usize;
    if pad == 0 || pad > 16 || pad > data.len() {
        return None;
    }
    let mut diff = 0u8;
    for &b in &data[data.len() - pad..] {
        diff |= b ^ (pad as u8);
    }
    if diff == 0 {
        Some(&data[..data.len() - pad])
    } else {
        None
    }
}

pub fn pkcs7_pad(data: &[u8]) -> Vec<u8> {
    let pad = 16 - (data.len() % 16);
    let mut out = Vec::with_capacity(data.len() + pad);
    out.extend_from_slice(data);
    out.resize(data.len() + pad, pad as u8);
    out
}

/// Constant-time slice equality check.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// OpenSSL `EVP_BytesToKey` key/IV derivation (single iteration, matching `openssl enc`).
pub fn evp_bytes_to_key(
    password: &[u8],
    salt: &[u8],
    key_len: usize,
    iv_len: usize,
    use_sha256: bool,
) -> Result<(Vec<u8>, Vec<u8>), CoreError> {
    let needed = key_len + iv_len;
    let mut derived = Vec::with_capacity(needed + 32);
    let mut prev: Vec<u8> = Vec::new();
    while derived.len() < needed {
        let mut buf = Vec::with_capacity(prev.len() + password.len() + salt.len());
        buf.extend_from_slice(&prev);
        buf.extend_from_slice(password);
        buf.extend_from_slice(salt);
        prev = if use_sha256 {
            sha256_digest(&buf).to_vec()
        } else {
            md5_digest(&buf)?.to_vec()
        };
        derived.extend_from_slice(&prev);
    }
    let key = derived[..key_len].to_vec();
    let iv = derived[key_len..key_len + iv_len].to_vec();
    Ok((key, iv))
}

#[cfg(windows)]
mod win_cng {
    use super::CoreError;
    use std::ffi::c_void;
    use std::ptr;

    type NTSTATUS = i32;
    type BcryptAlgHandle = *mut c_void;
    type BcryptKeyHandle = *mut c_void;
    type BcryptHashHandle = *mut c_void;

    const BCRYPT_ALG_HANDLE_HMAC_FLAG: u32 = 0x0000_0008;
    const BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION: u32 = 1;

    #[repr(C)]
    struct BcryptAuthenticatedCipherModeInfo {
        cb_size: u32,
        dw_info_version: u32,
        pb_nonce: *mut u8,
        cb_nonce: u32,
        pb_auth_data: *mut u8,
        cb_auth_data: u32,
        pb_tag: *mut u8,
        cb_tag: u32,
        pb_mac_context: *mut u8,
        cb_mac_context: u32,
        cb_aad: u32,
        cb_data: u64,
        dw_flags: u32,
    }

    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptOpenAlgorithmProvider(
            ph_algorithm: *mut BcryptAlgHandle,
            psz_alg_id: *const u16,
            psz_implementation: *const u16,
            dw_flags: u32,
        ) -> NTSTATUS;
        fn BCryptCloseAlgorithmProvider(h_algorithm: BcryptAlgHandle, dw_flags: u32) -> NTSTATUS;
        fn BCryptSetProperty(
            h_object: *mut c_void,
            psz_property: *const u16,
            pb_input: *const u8,
            cb_input: u32,
            dw_flags: u32,
        ) -> NTSTATUS;
        fn BCryptDeriveKeyPBKDF2(
            h_prf: BcryptAlgHandle,
            pb_password: *const u8,
            cb_password: u32,
            pb_salt: *const u8,
            cb_salt: u32,
            c_iterations: u64,
            pb_derived_key: *mut u8,
            cb_derived_key: u32,
            dw_flags: u32,
        ) -> NTSTATUS;
        fn BCryptCreateHash(
            h_algorithm: BcryptAlgHandle,
            ph_hash: *mut BcryptHashHandle,
            pb_hash_object: *mut u8,
            cb_hash_object: u32,
            pb_secret: *const u8,
            cb_secret: u32,
            dw_flags: u32,
        ) -> NTSTATUS;
        fn BCryptHashData(
            h_hash: BcryptHashHandle,
            pb_input: *const u8,
            cb_input: u32,
            dw_flags: u32,
        ) -> NTSTATUS;
        fn BCryptFinishHash(
            h_hash: BcryptHashHandle,
            pb_output: *mut u8,
            cb_output: u32,
            dw_flags: u32,
        ) -> NTSTATUS;
        fn BCryptDestroyHash(h_hash: BcryptHashHandle) -> NTSTATUS;
        fn BCryptGenerateSymmetricKey(
            h_algorithm: BcryptAlgHandle,
            ph_key: *mut BcryptKeyHandle,
            pb_key_object: *mut u8,
            cb_key_object: u32,
            pb_secret: *const u8,
            cb_secret: u32,
            dw_flags: u32,
        ) -> NTSTATUS;
        fn BCryptEncrypt(
            h_key: BcryptKeyHandle,
            pb_input: *const u8,
            cb_input: u32,
            p_padding_info: *mut c_void,
            pb_iv: *mut u8,
            cb_iv: u32,
            pb_output: *mut u8,
            cb_output: u32,
            pcb_result: *mut u32,
            dw_flags: u32,
        ) -> NTSTATUS;
        fn BCryptDecrypt(
            h_key: BcryptKeyHandle,
            pb_input: *const u8,
            cb_input: u32,
            p_padding_info: *mut c_void,
            pb_iv: *mut u8,
            cb_iv: u32,
            pb_output: *mut u8,
            cb_output: u32,
            pcb_result: *mut u32,
            dw_flags: u32,
        ) -> NTSTATUS;
        fn BCryptDestroyKey(h_key: BcryptKeyHandle) -> NTSTATUS;
        fn BCryptGenRandom(
            h_algorithm: BcryptAlgHandle,
            pb_buffer: *mut u8,
            cb_buffer: u32,
            dw_flags: u32,
        ) -> NTSTATUS;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            dw_flags: u32,
            lp_multi_byte_str: *const u8,
            cb_multi_byte: i32,
            lp_wide_char_str: *mut u16,
            cch_wide_char: i32,
        ) -> i32;
    }

    fn utf16_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn cng_err(op: &str, status: NTSTATUS) -> CoreError {
        CoreError::InvalidConfig(format!("CNG {op} failed: 0x{:08X}", status as u32))
    }

    struct AlgHandle(BcryptAlgHandle);
    impl AlgHandle {
        fn open(alg_id: &str, flags: u32) -> Result<Self, CoreError> {
            let mut h: BcryptAlgHandle = ptr::null_mut();
            let id = utf16_z(alg_id);
            let st = unsafe { BCryptOpenAlgorithmProvider(&mut h, id.as_ptr(), ptr::null(), flags) };
            if st < 0 || h.is_null() {
                return Err(cng_err(&format!("open {alg_id}"), st));
            }
            Ok(Self(h))
        }

        fn set_chaining_mode(&self, mode: &str) -> Result<(), CoreError> {
            let prop = utf16_z("ChainingMode");
            let val = utf16_z(mode);
            let st = unsafe {
                BCryptSetProperty(
                    self.0,
                    prop.as_ptr(),
                    val.as_ptr() as *const u8,
                    (val.len() * 2) as u32,
                    0,
                )
            };
            if st < 0 {
                return Err(cng_err(&format!("set {mode}"), st));
            }
            Ok(())
        }
    }
    impl Drop for AlgHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    BCryptCloseAlgorithmProvider(self.0, 0);
                }
            }
        }
    }

    struct KeyHandle(BcryptKeyHandle);
    impl KeyHandle {
        fn generate(alg: &AlgHandle, secret: &[u8]) -> Result<Self, CoreError> {
            let mut h: BcryptKeyHandle = ptr::null_mut();
            let st = unsafe {
                BCryptGenerateSymmetricKey(
                    alg.0,
                    &mut h,
                    ptr::null_mut(),
                    0,
                    secret.as_ptr(),
                    secret.len() as u32,
                    0,
                )
            };
            if st < 0 || h.is_null() {
                return Err(cng_err("generate key", st));
            }
            Ok(Self(h))
        }
    }
    impl Drop for KeyHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    BCryptDestroyKey(self.0);
                }
            }
        }
    }

    struct HashHandle(BcryptHashHandle);
    impl HashHandle {
        fn create(alg: &AlgHandle, secret: Option<&[u8]>) -> Result<Self, CoreError> {
            let mut h: BcryptHashHandle = ptr::null_mut();
            let (s_ptr, s_len) = match secret {
                Some(s) => (s.as_ptr(), s.len() as u32),
                None => (ptr::null(), 0),
            };
            let st =
                unsafe { BCryptCreateHash(alg.0, &mut h, ptr::null_mut(), 0, s_ptr, s_len, 0) };
            if st < 0 || h.is_null() {
                return Err(cng_err("create hash", st));
            }
            Ok(Self(h))
        }

        fn update(&self, data: &[u8]) -> Result<(), CoreError> {
            if data.is_empty() {
                return Ok(());
            }
            let st = unsafe { BCryptHashData(self.0, data.as_ptr(), data.len() as u32, 0) };
            if st < 0 {
                return Err(cng_err("hash data", st));
            }
            Ok(())
        }

        fn finish(&self, out: &mut [u8]) -> Result<(), CoreError> {
            let st = unsafe { BCryptFinishHash(self.0, out.as_mut_ptr(), out.len() as u32, 0) };
            if st < 0 {
                return Err(cng_err("finish hash", st));
            }
            Ok(())
        }
    }
    impl Drop for HashHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    BCryptDestroyHash(self.0);
                }
            }
        }
    }

    /// Reusable per-thread CNG HMAC-SHA1 handle for high-speed WinZip-AES PBKDF2 probing.
    pub struct CngHmacSha1(AlgHandle);
    impl CngHmacSha1 {
        pub fn new() -> Result<Self, CoreError> {
            Ok(Self(AlgHandle::open("SHA1", BCRYPT_ALG_HANDLE_HMAC_FLAG)?))
        }

        pub fn derive_pbkdf2(
            &self,
            password: &[u8],
            salt: &[u8],
            iterations: u64,
            out_len: usize,
        ) -> Result<Vec<u8>, CoreError> {
            let mut out = vec![0u8; out_len];
            let st = unsafe {
                BCryptDeriveKeyPBKDF2(
                    self.0 .0,
                    if password.is_empty() {
                        b"".as_ptr()
                    } else {
                        password.as_ptr()
                    },
                    password.len() as u32,
                    salt.as_ptr(),
                    salt.len() as u32,
                    iterations,
                    out.as_mut_ptr(),
                    out.len() as u32,
                    0,
                )
            };
            if st < 0 {
                return Err(cng_err("PBKDF2-SHA1", st));
            }
            Ok(out)
        }
    }

    pub fn random_bytes(buf: &mut [u8]) -> Result<(), CoreError> {
        // BCRYPT_USE_SYSTEM_PREFERRED_RNG = 0x2
        let st = unsafe { BCryptGenRandom(ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, 2) };
        if st < 0 {
            return Err(cng_err("gen random", st));
        }
        Ok(())
    }

    pub fn pbkdf2_hmac_sha1(
        password: &[u8],
        salt: &[u8],
        iterations: u64,
        out_len: usize,
    ) -> Result<Vec<u8>, CoreError> {
        let prf = CngHmacSha1::new()?;
        prf.derive_pbkdf2(password, salt, iterations, out_len)
    }

    pub fn pbkdf2_hmac_sha256(
        password: &[u8],
        salt: &[u8],
        iterations: u64,
        out_len: usize,
    ) -> Result<Vec<u8>, CoreError> {
        let alg = AlgHandle::open("SHA256", BCRYPT_ALG_HANDLE_HMAC_FLAG)?;
        let mut out = vec![0u8; out_len];
        let st = unsafe {
            BCryptDeriveKeyPBKDF2(
                alg.0,
                if password.is_empty() {
                    b"".as_ptr()
                } else {
                    password.as_ptr()
                },
                password.len() as u32,
                salt.as_ptr(),
                salt.len() as u32,
                iterations,
                out.as_mut_ptr(),
                out.len() as u32,
                0,
            )
        };
        if st < 0 {
            return Err(cng_err("PBKDF2-SHA256", st));
        }
        Ok(out)
    }

    pub fn hmac_sha1(key: &[u8], data: &[u8]) -> Result<[u8; 20], CoreError> {
        let alg = AlgHandle::open("SHA1", BCRYPT_ALG_HANDLE_HMAC_FLAG)?;
        let h = HashHandle::create(&alg, Some(key))?;
        h.update(data)?;
        let mut out = [0u8; 20];
        h.finish(&mut out)?;
        Ok(out)
    }

    pub fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<[u8; 32], CoreError> {
        let alg = AlgHandle::open("SHA256", BCRYPT_ALG_HANDLE_HMAC_FLAG)?;
        let h = HashHandle::create(&alg, Some(key))?;
        h.update(data)?;
        let mut out = [0u8; 32];
        h.finish(&mut out)?;
        Ok(out)
    }

    pub struct StreamingHmacSha1 {
        _alg: AlgHandle,
        hash: HashHandle,
    }

    impl StreamingHmacSha1 {
        pub fn new(key: &[u8]) -> Result<Self, CoreError> {
            let alg = AlgHandle::open("SHA1", BCRYPT_ALG_HANDLE_HMAC_FLAG)?;
            let hash = HashHandle::create(&alg, Some(key))?;
            Ok(Self { _alg: alg, hash })
        }

        pub fn update(&self, data: &[u8]) -> Result<(), CoreError> {
            self.hash.update(data)
        }

        pub fn finish(self) -> Result<[u8; 20], CoreError> {
            let mut out = [0u8; 20];
            self.hash.finish(&mut out)?;
            Ok(out)
        }
    }

    pub struct StreamingHmacSha256 {
        _alg: AlgHandle,
        hash: HashHandle,
    }

    impl StreamingHmacSha256 {
        pub fn new(key: &[u8]) -> Result<Self, CoreError> {
            let alg = AlgHandle::open("SHA256", BCRYPT_ALG_HANDLE_HMAC_FLAG)?;
            let hash = HashHandle::create(&alg, Some(key))?;
            Ok(Self { _alg: alg, hash })
        }

        pub fn update(&self, data: &[u8]) -> Result<(), CoreError> {
            self.hash.update(data)
        }

        pub fn finish(self) -> Result<[u8; 32], CoreError> {
            let mut out = [0u8; 32];
            self.hash.finish(&mut out)?;
            Ok(out)
        }
    }

    pub fn md5_digest(data: &[u8]) -> Result<[u8; 16], CoreError> {
        let alg = AlgHandle::open("MD5", 0)?;
        let h = HashHandle::create(&alg, None)?;
        h.update(data)?;
        let mut out = [0u8; 16];
        h.finish(&mut out)?;
        Ok(out)
    }

    pub fn aes_cbc_decrypt(
        key: &[u8],
        iv: &[u8; 16],
        ciphertext: &[u8],
        unpad: bool,
    ) -> Result<Vec<u8>, CoreError> {
        if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
            return Err(CoreError::InvalidConfig("AES-CBC ciphertext length invalid".into()));
        }
        let alg = AlgHandle::open("AES", 0)?;
        alg.set_chaining_mode("ChainingModeCBC")?;
        let kh = KeyHandle::generate(&alg, key)?;
        // CNG mutates pbIV in place; always pass a local copy.
        let mut iv_buf = *iv;
        let mut out = vec![0u8; ciphertext.len()];
        let mut out_len = 0u32;
        let st = unsafe {
            BCryptDecrypt(
                kh.0,
                ciphertext.as_ptr(),
                ciphertext.len() as u32,
                ptr::null_mut(),
                iv_buf.as_mut_ptr(),
                iv_buf.len() as u32,
                out.as_mut_ptr(),
                out.len() as u32,
                &mut out_len,
                0,
            )
        };
        if st < 0 {
            return Err(cng_err("AES-CBC decrypt", st));
        }
        out.truncate(out_len as usize);
        if unpad {
            let slice = super::pkcs7_unpad(&out)
                .ok_or_else(|| CoreError::InvalidConfig("invalid PKCS#7 padding".into()))?;
            return Ok(slice.to_vec());
        }
        Ok(out)
    }

    pub fn aes_cbc_encrypt(
        key: &[u8],
        iv: &[u8; 16],
        plaintext: &[u8],
        pad: bool,
    ) -> Result<Vec<u8>, CoreError> {
        let input = if pad {
            super::pkcs7_pad(plaintext)
        } else {
            if plaintext.len() % 16 != 0 {
                return Err(CoreError::InvalidConfig("AES-CBC plaintext must align to 16 bytes".into()));
            }
            plaintext.to_vec()
        };
        let alg = AlgHandle::open("AES", 0)?;
        alg.set_chaining_mode("ChainingModeCBC")?;
        let kh = KeyHandle::generate(&alg, key)?;
        let mut iv_buf = *iv;
        let mut out = vec![0u8; input.len()];
        let mut out_len = 0u32;
        let st = unsafe {
            BCryptEncrypt(
                kh.0,
                input.as_ptr(),
                input.len() as u32,
                ptr::null_mut(),
                iv_buf.as_mut_ptr(),
                iv_buf.len() as u32,
                out.as_mut_ptr(),
                out.len() as u32,
                &mut out_len,
                0,
            )
        };
        if st < 0 {
            return Err(cng_err("AES-CBC encrypt", st));
        }
        out.truncate(out_len as usize);
        Ok(out)
    }

    pub fn aes_gcm_decrypt(
        key: &[u8],
        nonce: &[u8],
        aad: &[u8],
        ciphertext: &[u8],
        tag: &[u8; 16],
    ) -> Result<Vec<u8>, CoreError> {
        let alg = AlgHandle::open("AES", 0)?;
        alg.set_chaining_mode("ChainingModeGCM")?;
        let kh = KeyHandle::generate(&alg, key)?;
        let mut nonce_buf = nonce.to_vec();
        let mut aad_buf = aad.to_vec();
        let mut tag_buf = *tag;
        let mut auth = BcryptAuthenticatedCipherModeInfo {
            cb_size: std::mem::size_of::<BcryptAuthenticatedCipherModeInfo>() as u32,
            dw_info_version: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
            pb_nonce: nonce_buf.as_mut_ptr(),
            cb_nonce: nonce_buf.len() as u32,
            pb_auth_data: if aad_buf.is_empty() {
                ptr::null_mut()
            } else {
                aad_buf.as_mut_ptr()
            },
            cb_auth_data: aad_buf.len() as u32,
            pb_tag: tag_buf.as_mut_ptr(),
            cb_tag: tag_buf.len() as u32,
            pb_mac_context: ptr::null_mut(),
            cb_mac_context: 0,
            cb_aad: 0,
            cb_data: 0,
            dw_flags: 0,
        };
        let mut out = vec![0u8; ciphertext.len()];
        let mut out_len = 0u32;
        let st = unsafe {
            BCryptDecrypt(
                kh.0,
                if ciphertext.is_empty() {
                    b"".as_ptr()
                } else {
                    ciphertext.as_ptr()
                },
                ciphertext.len() as u32,
                &mut auth as *mut _ as *mut c_void,
                ptr::null_mut(),
                0,
                if out.is_empty() {
                    ptr::null_mut()
                } else {
                    out.as_mut_ptr()
                },
                out.len() as u32,
                &mut out_len,
                0,
            )
        };
        if st < 0 {
            return Err(cng_err("AES-GCM decrypt", st));
        }
        out.truncate(out_len as usize);
        Ok(out)
    }

    pub fn aes_gcm_encrypt(
        key: &[u8],
        nonce: &[u8],
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<(Vec<u8>, [u8; 16]), CoreError> {
        let alg = AlgHandle::open("AES", 0)?;
        alg.set_chaining_mode("ChainingModeGCM")?;
        let kh = KeyHandle::generate(&alg, key)?;
        let mut nonce_buf = nonce.to_vec();
        let mut aad_buf = aad.to_vec();
        let mut tag_buf = [0u8; 16];
        let mut auth = BcryptAuthenticatedCipherModeInfo {
            cb_size: std::mem::size_of::<BcryptAuthenticatedCipherModeInfo>() as u32,
            dw_info_version: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
            pb_nonce: nonce_buf.as_mut_ptr(),
            cb_nonce: nonce_buf.len() as u32,
            pb_auth_data: if aad_buf.is_empty() {
                ptr::null_mut()
            } else {
                aad_buf.as_mut_ptr()
            },
            cb_auth_data: aad_buf.len() as u32,
            pb_tag: tag_buf.as_mut_ptr(),
            cb_tag: tag_buf.len() as u32,
            pb_mac_context: ptr::null_mut(),
            cb_mac_context: 0,
            cb_aad: 0,
            cb_data: 0,
            dw_flags: 0,
        };
        let mut out = vec![0u8; plaintext.len()];
        let mut out_len = 0u32;
        let st = unsafe {
            BCryptEncrypt(
                kh.0,
                if plaintext.is_empty() {
                    b"".as_ptr()
                } else {
                    plaintext.as_ptr()
                },
                plaintext.len() as u32,
                &mut auth as *mut _ as *mut c_void,
                ptr::null_mut(),
                0,
                if out.is_empty() {
                    ptr::null_mut()
                } else {
                    out.as_mut_ptr()
                },
                out.len() as u32,
                &mut out_len,
                0,
            )
        };
        if st < 0 {
            return Err(cng_err("AES-GCM encrypt", st));
        }
        out.truncate(out_len as usize);
        Ok((out, tag_buf))
    }

    /// WinZip AE-1/AE-2 CTR keystream helper (128-bit little-endian counter starting at 1).
    pub struct WinZipAesCtr {
        _alg: AlgHandle,
        key: KeyHandle,
        counter: u128,
        keystream: Vec<u8>,
        ks_pos: usize,
        blocks_buf: Vec<u8>,
    }

    impl WinZipAesCtr {
        pub fn new(key: &[u8]) -> Result<Self, CoreError> {
            let alg = AlgHandle::open("AES", 0)?;
            alg.set_chaining_mode("ChainingModeECB")?;
            let kh = KeyHandle::generate(&alg, key)?;
            Ok(Self {
                _alg: alg,
                key: kh,
                counter: 1,
                keystream: Vec::new(),
                ks_pos: 0,
                blocks_buf: Vec::new(),
            })
        }

        fn refill(&mut self, min_bytes: usize) -> Result<(), CoreError> {
            let blocks = ((min_bytes + 15) / 16).max(64).min(4096);
            let byte_len = blocks * 16;
            self.blocks_buf.resize(byte_len, 0);
            for i in 0..blocks {
                let le = self.counter.to_le_bytes();
                self.blocks_buf[i * 16..(i + 1) * 16].copy_from_slice(&le);
                self.counter = self.counter.wrapping_add(1);
            }
            self.keystream.resize(byte_len, 0);
            let mut out_len = 0u32;
            let st = unsafe {
                BCryptEncrypt(
                    self.key.0,
                    self.blocks_buf.as_ptr(),
                    byte_len as u32,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    0,
                    self.keystream.as_mut_ptr(),
                    byte_len as u32,
                    &mut out_len,
                    0,
                )
            };
            if st < 0 {
                return Err(cng_err("AES-ECB CTR block", st));
            }
            self.ks_pos = 0;
            Ok(())
        }

        pub fn apply(&mut self, data: &mut [u8]) -> Result<(), CoreError> {
            let mut off = 0usize;
            while off < data.len() {
                if self.ks_pos >= self.keystream.len() {
                    self.refill(data.len() - off)?;
                }
                let avail = self.keystream.len() - self.ks_pos;
                let n = avail.min(data.len() - off);
                for i in 0..n {
                    data[off + i] ^= self.keystream[self.ks_pos + i];
                }
                self.ks_pos += n;
                off += n;
            }
            Ok(())
        }
    }

    pub fn aes_winzip_ctr_crypt(key: &[u8], data: &[u8]) -> Result<Vec<u8>, CoreError> {
        let mut ctr = WinZipAesCtr::new(key)?;
        let mut out = data.to_vec();
        ctr.apply(&mut out)?;
        Ok(out)
    }

    /// Reusable AES-CBC streaming state for AESCrypt v2 large files.
    pub struct StreamingAesCbc {
        _alg: AlgHandle,
        key: KeyHandle,
        iv: [u8; 16],
    }

    impl StreamingAesCbc {
        pub fn new(key: &[u8], iv: [u8; 16]) -> Result<Self, CoreError> {
            let alg = AlgHandle::open("AES", 0)?;
            alg.set_chaining_mode("ChainingModeCBC")?;
            let kh = KeyHandle::generate(&alg, key)?;
            Ok(Self {
                _alg: alg,
                key: kh,
                iv,
            })
        }

        pub fn decrypt_blocks(&mut self, ct: &[u8]) -> Result<Vec<u8>, CoreError> {
            if ct.is_empty() {
                return Ok(Vec::new());
            }
            if ct.len() % 16 != 0 {
                return Err(CoreError::InvalidConfig("AES-CBC block misaligned".into()));
            }
            let mut out = vec![0u8; ct.len()];
            let mut out_len = 0u32;
            let st = unsafe {
                BCryptDecrypt(
                    self.key.0,
                    ct.as_ptr(),
                    ct.len() as u32,
                    ptr::null_mut(),
                    self.iv.as_mut_ptr(),
                    16,
                    out.as_mut_ptr(),
                    out.len() as u32,
                    &mut out_len,
                    0,
                )
            };
            if st < 0 {
                return Err(cng_err("AES-CBC stream decrypt", st));
            }
            out.truncate(out_len as usize);
            Ok(out)
        }
    }

    fn decode_codepage(raw: &[u8], cp: u32, strict: bool) -> Option<String> {
        if raw.is_empty() {
            return Some(String::new());
        }
        // MB_ERR_INVALID_CHARS = 0x00000008
        let flags = if strict { 0x0000_0008 } else { 0 };
        let needed = unsafe {
            MultiByteToWideChar(cp, flags, raw.as_ptr(), raw.len() as i32, ptr::null_mut(), 0)
        };
        if needed <= 0 {
            return None;
        }
        let mut wide = vec![0u16; needed as usize];
        let written = unsafe {
            MultiByteToWideChar(
                cp,
                flags,
                raw.as_ptr(),
                raw.len() as i32,
                wide.as_mut_ptr(),
                wide.len() as i32,
            )
        };
        if written <= 0 {
            return None;
        }
        wide.truncate(written as usize);
        Some(String::from_utf16_lossy(&wide))
    }

    /// Decodes a ZIP entry filename using UTF-8 flag, then GBK (CP936), Shift-JIS (CP932), CP437.
    pub fn decode_zip_filename(raw: &[u8], utf8_flag: bool) -> String {
        if utf8_flag {
            return String::from_utf8_lossy(raw).into_owned();
        }
        if let Ok(s) = std::str::from_utf8(raw) {
            return s.to_string();
        }
        for cp in [936u32, 932u32] {
            if let Some(s) = decode_codepage(raw, cp, true) {
                if !s.chars().any(|c| c.is_control()) {
                    return s;
                }
            }
        }
        decode_codepage(raw, 437, false).unwrap_or_else(|| String::from_utf8_lossy(raw).into_owned())
    }
}

#[cfg(windows)]
pub use win_cng::*;

#[cfg(not(windows))]
mod non_win_stub {
    use super::CoreError;
    pub struct CngHmacSha1;
    impl CngHmacSha1 {
        pub fn new() -> Result<Self, CoreError> {
            Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
        }
        pub fn derive_pbkdf2(
            &self,
            _pw: &[u8],
            _salt: &[u8],
            _iter: u64,
            _out_len: usize,
        ) -> Result<Vec<u8>, CoreError> {
            Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
        }
    }
    pub struct StreamingHmacSha1;
    impl StreamingHmacSha1 {
        pub fn new(_key: &[u8]) -> Result<Self, CoreError> {
            Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
        }
        pub fn update(&self, _data: &[u8]) -> Result<(), CoreError> { Ok(()) }
        pub fn finish(self) -> Result<[u8; 20], CoreError> { Ok([0u8; 20]) }
    }
    pub struct StreamingHmacSha256;
    impl StreamingHmacSha256 {
        pub fn new(_key: &[u8]) -> Result<Self, CoreError> {
            Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
        }
        pub fn update(&self, _data: &[u8]) -> Result<(), CoreError> { Ok(()) }
        pub fn finish(self) -> Result<[u8; 32], CoreError> { Ok([0u8; 32]) }
    }
    pub struct WinZipAesCtr;
    impl WinZipAesCtr {
        pub fn new(_key: &[u8]) -> Result<Self, CoreError> {
            Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
        }
        pub fn apply(&mut self, _data: &mut [u8]) -> Result<(), CoreError> { Ok(()) }
    }
    pub struct StreamingAesCbc;
    impl StreamingAesCbc {
        pub fn new(_key: &[u8], _iv: [u8; 16]) -> Result<Self, CoreError> {
            Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
        }
        pub fn decrypt_blocks(&mut self, _ct: &[u8]) -> Result<Vec<u8>, CoreError> {
            Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
        }
    }
    pub fn random_bytes(_buf: &mut [u8]) -> Result<(), CoreError> {
        Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
    }
    pub fn pbkdf2_hmac_sha1(_pw: &[u8], _salt: &[u8], _it: u64, _n: usize) -> Result<Vec<u8>, CoreError> {
        Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
    }
    pub fn pbkdf2_hmac_sha256(_pw: &[u8], _salt: &[u8], _it: u64, _n: usize) -> Result<Vec<u8>, CoreError> {
        Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
    }
    pub fn hmac_sha1(_k: &[u8], _d: &[u8]) -> Result<[u8; 20], CoreError> {
        Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
    }
    pub fn hmac_sha256(_k: &[u8], _d: &[u8]) -> Result<[u8; 32], CoreError> {
        Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
    }
    pub fn md5_digest(_d: &[u8]) -> Result<[u8; 16], CoreError> {
        Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
    }
    pub fn aes_cbc_decrypt(_k: &[u8], _iv: &[u8; 16], _ct: &[u8], _u: bool) -> Result<Vec<u8>, CoreError> {
        Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
    }
    pub fn aes_cbc_encrypt(_k: &[u8], _iv: &[u8; 16], _pt: &[u8], _p: bool) -> Result<Vec<u8>, CoreError> {
        Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
    }
    pub fn aes_gcm_decrypt(_k: &[u8], _n: &[u8], _a: &[u8], _ct: &[u8], _t: &[u8; 16]) -> Result<Vec<u8>, CoreError> {
        Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
    }
    pub fn aes_gcm_encrypt(_k: &[u8], _n: &[u8], _a: &[u8], _pt: &[u8]) -> Result<(Vec<u8>, [u8; 16]), CoreError> {
        Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
    }
    pub fn aes_winzip_ctr_crypt(_k: &[u8], _d: &[u8]) -> Result<Vec<u8>, CoreError> {
        Err(CoreError::InvalidConfig("CNG is only available on Windows".into()))
    }
    pub fn decode_zip_filename(raw: &[u8], _utf8_flag: bool) -> String {
        String::from_utf8_lossy(raw).into_owned()
    }
}

#[cfg(not(windows))]
pub use non_win_stub::*;
