use crate::CoreError;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Recognized archive magics for carving & stream scanning.
pub const ARCHIVE_MAGICS: &[(&[u8], &str)] = &[
    (b"PK\x03\x04", "zip"),
    (b"Rar!\x1a\x07\x01\x00", "rar5"),
    (b"Rar!\x1a\x07\x00", "rar4"),
    (b"7z\xbc\xaf\x27\x1c", "7z"),
    (b"\x1f\x8b\x08", "gzip"),
    (b"BZh", "bzip2"),
    (b"\xfd7zXZ\x00", "xz"),
    (b"\x28\xb5\x2f\xfd", "zstd"),
    (b"MSCF", "cab"),
];

/// Magic bytes strictly used for deep stream scanning (avoiding overly short false positives like `BZh`).
const STREAM_SCAN_MAGICS: &[(&[u8], &str)] = &[
    (b"PK\x03\x04", "zip"),
    (b"Rar!\x1a\x07\x01\x00", "rar5"),
    (b"Rar!\x1a\x07\x00", "rar4"),
    (b"7z\xbc\xaf\x27\x1c", "7z"),
    (b"\xfd7zXZ\x00", "xz"),
    (b"\x28\xb5\x2f\xfd", "zstd"),
    (b"\x1f\x8b\x08", "gzip"),
    (b"BZh", "bzip2"),
];

#[derive(Debug, Clone)]
pub struct ApateInfo {
    pub payload_offset: u64,
    pub fake_header_len: u64,
    pub orig_header_len: u64,
    pub real_kind: String,
}

#[derive(Debug, Clone)]
pub struct MkvAttachmentInfo {
    pub index: usize,
    pub file_name: String,
    pub mime_type: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct XorInfo {
    pub key: u8,
    pub real_kind: String,
    pub is_bitwise_not: bool,
}

pub fn sniff_archive_magic(bytes: &[u8]) -> Option<&'static str> {
    for &(magic, kind) in ARCHIVE_MAGICS {
        if bytes.len() >= magic.len() && &bytes[..magic.len()] == magic {
            return Some(kind);
        }
    }
    if bytes.len() >= 262 && &bytes[257..262] == b"ustar" {
        return Some("tar");
    }
    None
}

pub fn sniff_stream_magic_at(bytes: &[u8]) -> Option<&'static str> {
    for &(magic, kind) in STREAM_SCAN_MAGICS {
        if bytes.len() >= magic.len() && &bytes[..magic.len()] == magic {
            if kind == "bzip2" {
                // Require valid block size digit '1'..'9' and pi header byte 0x31
                if bytes.len() < 5 || !(b'1'..=b'9').contains(&bytes[3]) || bytes[4] != 0x31 {
                    continue;
                }
            }
            if kind == "gzip" {
                // Require valid flags / xfl sanity
                if bytes.len() < 10 || (bytes[3] & 0xE0) != 0 {
                    continue;
                }
            }
            return Some(kind);
        }
    }
    None
}

fn find_first_magic_in_buf(buf: &[u8], start: usize, strict: bool) -> Option<(usize, &'static str)> {
    let slice = buf.get(start..)?;
    let mut best: Option<(usize, &'static str)> = None;
    let magics = if strict { STREAM_SCAN_MAGICS } else { ARCHIVE_MAGICS };
    for &(magic, kind) in magics {
        let mut search_from = 0usize;
        while search_from + magic.len() <= slice.len() {
            let rel = match find_subslice(&slice[search_from..], magic) {
                Some(i) => search_from + i,
                None => break,
            };
            if best.map(|(bi, _)| rel >= bi).unwrap_or(false) {
                break;
            }
            if strict {
                if sniff_stream_magic_at(&slice[rel..]).is_some() {
                    best = Some((rel, kind));
                    break;
                }
            } else {
                best = Some((rel, kind));
                break;
            }
            search_from = rel + 1;
        }
    }
    best.map(|(idx, kind)| (start + idx, kind))
}

pub fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > haystack.len() {
        return None;
    }
    let first = needle[0];
    let mut i = 0usize;
    let limit = haystack.len() - needle.len();
    while i <= limit {
        let rel = haystack[i..=limit].iter().position(|&b| b == first)?;
        let pos = i + rel;
        if &haystack[pos..pos + needle.len()] == needle {
            return Some(pos);
        }
        i = pos + 1;
    }
    None
}

fn rfind_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .rposition(|w| w == needle)
}

/// Streams a file in 1 MiB chunks with 32-byte overlap to find the earliest archive magic.
pub fn find_magic_in_file(path: &Path, start_offset: u64, strict: bool) -> io::Result<Option<(u64, &'static str)>> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    if start_offset >= size {
        return Ok(None);
    }
    f.seek(SeekFrom::Start(start_offset))?;
    const CHUNK: usize = 1024 * 1024;
    const OVERLAP: usize = 32;
    let mut buf = vec![0u8; CHUNK + OVERLAP];
    let mut carry = 0usize;
    let mut base_off = start_offset;
    loop {
        let n = f.read(&mut buf[carry..carry + CHUNK])?;
        if n == 0 {
            break;
        }
        let valid_len = carry + n;
        if let Some((idx, kind)) = find_first_magic_in_buf(&buf[..valid_len], 0, strict) {
            return Ok(Some((base_off + idx as u64, kind)));
        }
        if n < CHUNK {
            break;
        }
        let keep = OVERLAP.min(valid_len);
        buf.copy_within(valid_len - keep..valid_len, 0);
        base_off += (valid_len - keep) as u64;
        carry = keep;
    }
    Ok(None)
}

fn is_valid_fourcc(bytes: &[u8]) -> bool {
    bytes.len() == 4 && bytes.iter().all(|&b| (0x20..=0x7E).contains(&b))
}

/// Walks ISO-BMFF (MP4/MOV) top-level boxes strictly by box length so fake magics inside `mdat`
/// are never misinterpreted as payloads.
pub fn mp4_logical_end(path: &Path, file_size: u64) -> u64 {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(_) => return file_size,
    };
    let mut pos = 0u64;
    let mut hdr = [0u8; 16];
    let mut boxes_seen = 0u64;
    while pos + 8 <= file_size {
        if f.seek(SeekFrom::Start(pos)).is_err() {
            break;
        }
        let want = (file_size - pos).min(16) as usize;
        if f.read_exact(&mut hdr[..want]).is_err() {
            break;
        }
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let typ = &hdr[4..8];
        if !is_valid_fourcc(typ) {
            break;
        }
        let box_size = if size32 == 1 {
            if want < 16 {
                break;
            }
            u64::from_be_bytes([
                hdr[8], hdr[9], hdr[10], hdr[11], hdr[12], hdr[13], hdr[14], hdr[15],
            ])
        } else if size32 == 0 {
            return file_size;
        } else {
            size32 as u64
        };
        if box_size < 8 || pos.saturating_add(box_size) > file_size {
            break;
        }
        pos += box_size;
        boxes_seen += 1;
        if boxes_seen > 1_000_000 {
            break;
        }
    }
    pos
}

/// Walks PNG chunks strictly starting at offset 8 until `IEND`.
pub fn png_logical_end(path: &Path, file_size: u64) -> u64 {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(_) => return file_size,
    };
    let mut pos = 8u64;
    let mut hdr = [0u8; 8];
    let mut chunks = 0u64;
    while pos + 12 <= file_size {
        if f.seek(SeekFrom::Start(pos)).is_err() || f.read_exact(&mut hdr).is_err() {
            return file_size;
        }
        let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let typ = &hdr[4..8];
        let next = match pos.checked_add(12).and_then(|v| v.checked_add(len)) {
            Some(v) if v <= file_size => v,
            _ => return pos,
        };
        pos = next;
        if typ == b"IEND" {
            return pos;
        }
        chunks += 1;
        if chunks > 500_000 {
            break;
        }
    }
    file_size
}

/// Walks JPEG marker segments to SOS, then scans entropy bytes for EOI (`FF D9`).
/// Falls back to scanning backward from EOF when given minimal synthetic JPEG shells.
pub fn jpeg_logical_end(path: &Path, file_size: u64) -> u64 {
    if file_size < 4 {
        return file_size;
    }
    // O(1) fast path: normal JPEGs end with EOI (FF D9)
    if let Ok(mut f) = File::open(path) {
        if f.seek(SeekFrom::Start(file_size - 2)).is_ok() {
            let mut tail = [0u8; 2];
            if f.read_exact(&mut tail).is_ok() && tail == [0xFF, 0xD9] {
                return file_size;
            }
        }
    }
    // First attempt strict marker walk when file starts with FF D8
    if let Ok(mut f) = File::open(path) {
        let mut head = [0u8; 2];
        if f.read_exact(&mut head).is_ok() && head == [0xFF, 0xD8] {
            if let Some(end) = jpeg_walk_markers(&mut f, file_size) {
                return end;
            }
        }
    }
    // Fallback: scan up to last 64 MiB (or whole file if smaller) for FF D9
    if let Ok(mut f) = File::open(path) {
        let scan_len = file_size.min(64 * 1024 * 1024);
        let start = file_size - scan_len;
        if f.seek(SeekFrom::Start(start)).is_ok() {
            let mut data = vec![0u8; scan_len as usize];
            if f.read_exact(&mut data).is_ok() {
                if let Some(idx) = rfind_subslice(&data, &[0xFF, 0xD9]) {
                    return start + idx as u64 + 2;
                }
            }
        }
    }
    file_size
}

fn jpeg_walk_markers(f: &mut File, file_size: u64) -> Option<u64> {
    let mut pos = 2u64;
    let mut b2 = [0u8; 2];
    while pos + 2 <= file_size {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut marker_prefix = [0u8; 1];
        f.read_exact(&mut marker_prefix).ok()?;
        if marker_prefix[0] != 0xFF {
            return None;
        }
        // Skip fill bytes 0xFF
        let mut marker = 0xFFu8;
        while marker == 0xFF {
            let mut m = [0u8; 1];
            f.read_exact(&mut m).ok()?;
            marker = m[0];
            pos += 1;
        }
        pos += 1;
        if marker == 0xD9 {
            return Some(pos);
        }
        if marker == 0x00 || (0xD0..=0xD8).contains(&marker) || marker == 0x01 {
            continue;
        }
        if pos + 2 > file_size {
            return None;
        }
        f.read_exact(&mut b2).ok()?;
        let seg_len = u16::from_be_bytes(b2) as u64;
        if seg_len < 2 || pos + seg_len > file_size {
            return None;
        }
        pos += seg_len;
        if marker == 0xDA {
            // SOS reached: scan entropy-coded data skipping FF 00 and RST markers (FF D0..D7)
            f.seek(SeekFrom::Start(pos)).ok()?;
            let mut buf = vec![0u8; 64 * 1024];
            let mut cur = pos;
            let mut prev_ff = false;
            while cur < file_size {
                let n = f.read(&mut buf).ok()?;
                if n == 0 {
                    break;
                }
                for (i, &byte) in buf[..n].iter().enumerate() {
                    if prev_ff {
                        prev_ff = false;
                        if byte == 0xFF {
                            prev_ff = true;
                            continue;
                        }
                        if byte == 0x00 || (0xD0..=0xD7).contains(&byte) {
                            continue;
                        }
                        if byte == 0xD9 {
                            return Some(cur + i as u64 + 1);
                        }
                    } else if byte == 0xFF {
                        prev_ff = true;
                    }
                }
                cur += n as u64;
            }
            return None;
        }
    }
    None
}

pub fn gif_logical_end(path: &Path, file_size: u64) -> u64 {
    if file_size == 0 {
        return 0;
    }
    // O(1) fast path: normal GIFs end with trailer byte ';' (0x3B)
    if let Ok(mut f) = File::open(path) {
        if f.seek(SeekFrom::Start(file_size - 1)).is_ok() {
            let mut tail = [0u8; 1];
            if f.read_exact(&mut tail).is_ok() && tail[0] == 0x3B {
                return file_size;
            }
        }
    }
    let scan_len = file_size.min(64 * 1024 * 1024);
    let start = file_size - scan_len;
    if let Ok(mut f) = File::open(path) {
        if f.seek(SeekFrom::Start(start)).is_ok() {
            let mut data = vec![0u8; scan_len as usize];
            if f.read_exact(&mut data).is_ok() {
                // Find the earliest archive magic after a GIF trailer byte ';' (0x3B)
                let mut idx = data.len();
                while let Some(pos) = data[..idx].iter().rposition(|&b| b == 0x3B) {
                    let abs_after = start + pos as u64 + 1;
                    if abs_after < file_size {
                        if let Some(tail_slice) = data.get(pos + 1..data.len().min(pos + 17)) {
                            if sniff_archive_magic(tail_slice).is_some() {
                                return abs_after;
                            }
                        }
                    }
                    idx = pos;
                    if idx == 0 {
                        break;
                    }
                }
                // Fallback to last ';'
                if let Some(pos) = data.iter().rposition(|&b| b == 0x3B) {
                    return start + pos as u64 + 1;
                }
            }
        }
    }
    file_size
}

pub fn logical_end(path: &Path, head: &[u8], file_size: u64, shell_kind: &str) -> u64 {
    match shell_kind {
        "jpeg" => jpeg_logical_end(path, file_size),
        "png" => png_logical_end(path, file_size),
        "gif" => gif_logical_end(path, file_size),
        "riff" => {
            if head.len() >= 8 {
                let real = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64 + 8;
                real.min(file_size)
            } else {
                file_size
            }
        }
        "mp4" => mp4_logical_end(path, file_size),
        _ => file_size,
    }
}

pub fn find_appended_payload(
    path: &Path,
    start: u64,
    strict: bool,
) -> Option<(u64, &'static str)> {
    find_magic_in_file(path, start, strict).ok().flatten()
}

/// Inspects PE sections and searches the PE overlay for an appended archive (SFX).
/// Returns `(payload_offset, overlay_start, kind)`.
pub fn find_pe_overlay_payload(path: &Path) -> Option<(u64, u64, &'static str)> {
    let mut f = File::open(path).ok()?;
    let file_size = f.metadata().ok()?.len();
    let hdr_len = (file_size as usize).min(64 * 1024);
    let mut hdr = vec![0u8; hdr_len];
    f.read_exact(&mut hdr).ok()?;
    if hdr.len() < 0x40 || &hdr[..2] != b"MZ" {
        return None;
    }
    let pe_off = u32::from_le_bytes([hdr[0x3C], hdr[0x3D], hdr[0x3E], hdr[0x3F]]) as usize;
    if pe_off + 24 > hdr.len() || &hdr[pe_off..pe_off + 4] != b"PE\0\0" {
        return None;
    }
    let nsec = u16::from_le_bytes([hdr[pe_off + 6], hdr[pe_off + 7]]) as usize;
    let opt_size = u16::from_le_bytes([hdr[pe_off + 20], hdr[pe_off + 21]]) as usize;
    let sec_off = pe_off + 24 + opt_size;
    let mut overlay_start = 0u64;
    for i in 0..nsec.min(96) {
        let o = sec_off + i * 40;
        if o + 24 > hdr.len() {
            break;
        }
        let raw_size = u32::from_le_bytes([hdr[o + 16], hdr[o + 17], hdr[o + 18], hdr[o + 19]]) as u64;
        let raw_ptr = u32::from_le_bytes([hdr[o + 20], hdr[o + 21], hdr[o + 22], hdr[o + 23]]) as u64;
        overlay_start = overlay_start.max(raw_ptr.saturating_add(raw_size));
    }
    if overlay_start == 0 || overlay_start >= file_size {
        return None;
    }
    let (off, kind) = find_magic_in_file(path, overlay_start, true).ok().flatten()?;
    Some((off, overlay_start, kind))
}

/// Detects Apate header-swap format:
/// `[fake_header F][payload][reversed(orig_header) O][u32le orig_len][u32le fake_len]`
pub fn find_apate_payload(path: &Path) -> Option<ApateInfo> {
    const MAX_HDR: u64 = 4096;
    let mut f = File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    if size < 32 {
        return None;
    }
    f.seek(SeekFrom::Start(size - 8)).ok()?;
    let mut tail = [0u8; 8];
    f.read_exact(&mut tail).ok()?;
    let orig_len = u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]) as u64;
    let fake_len = u32::from_le_bytes([tail[4], tail[5], tail[6], tail[7]]) as u64;
    if !(4..=MAX_HDR).contains(&orig_len) || !(4..=MAX_HDR).contains(&fake_len) {
        return None;
    }
    if orig_len + fake_len + 8 >= size {
        return None;
    }
    f.seek(SeekFrom::Start(size - 8 - orig_len)).ok()?;
    let mut rev_hdr = vec![0u8; orig_len as usize];
    f.read_exact(&mut rev_hdr).ok()?;
    rev_hdr.reverse();
    let kind = sniff_archive_magic(&rev_hdr)?;
    Some(ApateInfo {
        payload_offset: fake_len,
        fake_header_len: fake_len,
        orig_header_len: orig_len,
        real_kind: kind.to_string(),
    })
}

/// Detects single-byte XOR (keys 1..=255, including 0xFF bitwise NOT) obfuscated archives.
pub fn detect_xor_obfuscation(path: &Path) -> Option<XorInfo> {
    let mut f = File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    if size < 16 {
        return None;
    }
    let mut head = [0u8; 16];
    f.read_exact(&mut head).ok()?;
    let mut xored = [0u8; 16];

    for key in 1u8..=255u8 {
        for i in 0..16 {
            xored[i] = head[i] ^ key;
        }
        // Check strong multi-byte archive magics
        if &xored[..8] == b"Rar!\x1a\x07\x01\x00" {
            return Some(XorInfo {
                key,
                real_kind: "rar5".into(),
                is_bitwise_not: key == 0xFF,
            });
        }
        if &xored[..7] == b"Rar!\x1a\x07\x00" {
            return Some(XorInfo {
                key,
                real_kind: "rar4".into(),
                is_bitwise_not: key == 0xFF,
            });
        }
        if &xored[..6] == b"7z\xbc\xaf\x27\x1c" {
            return Some(XorInfo {
                key,
                real_kind: "7z".into(),
                is_bitwise_not: key == 0xFF,
            });
        }
        if &xored[..6] == b"\xfd7zXZ\x00" {
            return Some(XorInfo {
                key,
                real_kind: "xz".into(),
                is_bitwise_not: key == 0xFF,
            });
        }
        if &xored[..4] == b"\x28\xb5\x2f\xfd" {
            // Confirm reasonable frame header descriptor bytes after magic (avoid false positives)
            let fhd = xored[4];
            if (fhd & 0x18) == 0 && size >= 18 {
                return Some(XorInfo {
                    key,
                    real_kind: "zstd".into(),
                    is_bitwise_not: key == 0xFF,
                });
            }
        }
        if &xored[..4] == b"PK\x03\x04" {
            // Verify ZIP tail also contains XORed EOCD (PK\x05\x06) to avoid false positives
            let tail_len = size.min(66 * 1024);
            let mut tail = vec![0u8; tail_len as usize];
            if f.seek(SeekFrom::Start(size - tail_len)).is_ok() && f.read_exact(&mut tail).is_ok() {
                let target = [b'P' ^ key, b'K' ^ key, 0x05 ^ key, 0x06 ^ key];
                if rfind_subslice(&tail, &target).is_some() {
                    return Some(XorInfo {
                        key,
                        real_kind: "zip".into(),
                        is_bitwise_not: key == 0xFF,
                    });
                }
            }
        }
    }
    None
}

/// Streams bytes from `offset..EOF` into `out_path`.
pub fn carve_tail(
    src_path: &Path,
    offset: u64,
    out_path: &Path,
    cancel: &AtomicBool,
) -> Result<(), CoreError> {
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut src = File::open(src_path)?;
    src.seek(SeekFrom::Start(offset))?;
    let mut dst = File::create(out_path)?;
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CoreError::InvalidConfig("cancelled".into()));
        }
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
    }
    dst.flush()?;
    Ok(())
}

/// Rebuilds an Apate-masked file back to its original header + payload.
pub fn apate_restore(
    src_path: &Path,
    info: &ApateInfo,
    out_path: &Path,
    cancel: &AtomicBool,
) -> Result<(), CoreError> {
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut src = File::open(src_path)?;
    let size = src.metadata()?.len();
    let tail_start = size
        .checked_sub(8 + info.orig_header_len)
        .ok_or_else(|| CoreError::InvalidConfig("apate file truncated".into()))?;
    src.seek(SeekFrom::Start(tail_start))?;
    let mut orig_hdr = vec![0u8; info.orig_header_len as usize];
    src.read_exact(&mut orig_hdr)?;
    orig_hdr.reverse();

    let mut dst = File::create(out_path)?;
    dst.write_all(&orig_hdr)?;
    src.seek(SeekFrom::Start(info.payload_offset))?;
    let mut remaining = tail_start
        .checked_sub(info.payload_offset)
        .ok_or_else(|| CoreError::InvalidConfig("apate payload offset invalid".into()))?;
    let mut buf = vec![0u8; 1024 * 1024];
    while remaining > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Err(CoreError::InvalidConfig("cancelled".into()));
        }
        let want = (remaining as usize).min(buf.len());
        let n = src.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    dst.flush()?;
    Ok(())
}

/// Applies repeating-key XOR (or single-byte XOR / bitwise NOT) streaming to `out_path`.
pub fn xor_restore(
    src_path: &Path,
    key: &[u8],
    out_path: &Path,
    cancel: &AtomicBool,
) -> Result<(), CoreError> {
    if key.is_empty() {
        return Err(CoreError::InvalidConfig("XOR key is empty".into()));
    }
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut src = File::open(src_path)?;
    let mut dst = File::create(out_path)?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut offset = 0usize;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CoreError::InvalidConfig("cancelled".into()));
        }
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for i in 0..n {
            buf[i] ^= key[(offset + i) % key.len()];
        }
        offset = (offset + n) % key.len();
        dst.write_all(&buf[..n])?;
    }
    dst.flush()?;
    Ok(())
}

fn read_ebml_vint_size(data: &[u8], pos: usize) -> Option<(u64, usize)> {
    let first = *data.get(pos)?;
    if first == 0 {
        return None;
    }
    let mut mask = 0x80u8;
    let mut len = 1usize;
    while len <= 8 && (first & mask) == 0 {
        mask >>= 1;
        len += 1;
    }
    if len > 8 || pos + len > data.len() {
        return None;
    }
    let mut val = (first & (mask - 1)) as u64;
    for i in 1..len {
        val = (val << 8) | (data[pos + i] as u64);
    }
    Some((val, pos + len))
}

fn read_ebml_id(data: &[u8], pos: usize) -> Option<(u32, usize)> {
    let first = *data.get(pos)?;
    if first == 0 {
        return None;
    }
    let mut mask = 0x80u8;
    let mut len = 1usize;
    while len <= 4 && (first & mask) == 0 {
        mask >>= 1;
        len += 1;
    }
    if len > 4 || pos + len > data.len() {
        return None;
    }
    let mut id = 0u32;
    for i in 0..len {
        id = (id << 8) | (data[pos + i] as u32);
    }
    Some((id, pos + len))
}

/// Lightweight EBML scanner to enumerate MKV `Attachments` (`0x1941A469`) entries.
pub fn detect_mkv_attachments(path: &Path) -> Vec<MkvAttachmentInfo> {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };
    let size = match f.metadata() {
        Ok(m) => m.len(),
        Err(_) => return Vec::new(),
    };
    // Scan head (up to 4 MiB) + tail (up to 4 MiB) for EBML Attachments element ID 0x1941A469.
    const WINDOW: u64 = 4 * 1024 * 1024;
    let mut regions: Vec<(u64, usize)> = vec![(0, size.min(WINDOW) as usize)];
    if size > WINDOW {
        regions.push((size - WINDOW, WINDOW as usize));
    }
    let mut results = Vec::new();
    for (start, len) in regions {
        if f.seek(SeekFrom::Start(start)).is_err() {
            continue;
        }
        let mut buf = vec![0u8; len];
        if f.read_exact(&mut buf).is_err() {
            continue;
        }
        let mut search_from = 0usize;
        while let Some(rel) = find_subslice(&buf[search_from..], &[0x19, 0x41, 0xA4, 0x69]) {
            let att_pos = search_from + rel;
            search_from = att_pos + 4;
            if let Some((att_size, body_start)) = read_ebml_vint_size(&buf, att_pos + 4) {
                let body_end = (body_start as u64)
                    .saturating_add(att_size)
                    .min(buf.len() as u64) as usize;
                let mut cur = body_start;
                while cur < body_end {
                    let (id, next) = match read_ebml_id(&buf, cur) {
                        Some(v) => v,
                        None => break,
                    };
                    let (el_size, el_start) = match read_ebml_vint_size(&buf, next) {
                        Some(v) => v,
                        None => break,
                    };
                    let el_end = (el_start as u64)
                        .saturating_add(el_size)
                        .min(body_end as u64) as usize;
                    if id == 0x61A7 {
                        // AttachedFile
                        let mut file_name = String::new();
                        let mut mime_type = String::new();
                        let mut data_size = 0u64;
                        let mut inner = el_start;
                        while inner < el_end {
                            let (iid, inext) = match read_ebml_id(&buf, inner) {
                                Some(v) => v,
                                None => break,
                            };
                            let (isize, istart) = match read_ebml_vint_size(&buf, inext) {
                                Some(v) => v,
                                None => break,
                            };
                            let iend = (istart as u64)
                                .saturating_add(isize)
                                .min(el_end as u64) as usize;
                            match iid {
                                0x466E => {
                                    file_name = String::from_utf8_lossy(&buf[istart..iend])
                                        .trim_matches('\0')
                                        .to_string();
                                }
                                0x4660 => {
                                    mime_type = String::from_utf8_lossy(&buf[istart..iend])
                                        .trim_matches('\0')
                                        .to_string();
                                }
                                0x465C => {
                                    data_size = isize;
                                }
                                _ => {}
                            }
                            if iend <= inner {
                                break;
                            }
                            inner = iend;
                        }
                        if !file_name.is_empty() {
                            results.push(MkvAttachmentInfo {
                                index: results.len() + 1,
                                file_name,
                                mime_type,
                                size: data_size,
                            });
                        }
                    }
                    if el_end <= cur {
                        break;
                    }
                    cur = el_end;
                }
                if !results.is_empty() {
                    return results;
                }
            }
        }
    }
    results
}
