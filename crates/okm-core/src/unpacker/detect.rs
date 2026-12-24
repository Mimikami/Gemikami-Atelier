use crate::unpacker::carve::{
    detect_mkv_attachments, detect_xor_obfuscation, find_apate_payload, find_appended_payload,
    find_pe_overlay_payload, logical_end, sniff_archive_magic,
};
use crate::unpacker::dictionary::UnpackSettings;
use crate::unpacker::engines::{
    list_archive_7z_summary, EngineInfo, EngineKind, MAX_TECH_LIST_ENTRIES,
};
use crate::unpacker::volumes::{discover_volumes_in_set, VolumeInfo};
use std::collections::HashSet;
use crate::unpacker::zip_fast::{find_zip_eocd, parse_zip_entries};
use crate::CoreError;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const PACKAGE_EXTS: &[&str] = &[
    ".apk", ".aab", ".ipa", ".apkm", ".docx", ".xlsx", ".pptx", ".odt", ".ods", ".odp", ".epub",
    ".jar", ".war", ".xpi", ".crx", ".vsix", ".nupkg", ".whl",
];

const ARCHIVE_EXTS: &[&str] = &[
    ".zip", ".rar", ".7z", ".tar", ".gz", ".bz2", ".xz", ".zst", ".cab", ".tgz", ".tbz2", ".txz",
    ".tzst",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrepStep {
    SplitAssemble,
    CarveTail,
    CarvePeOverlay,
    CarveStream,
    ApateRestore,
    MkvExtract,
    DecryptPenc,
    DecryptOpenssl,
    DecryptAesCrypt,
    DecryptFernet,
    DecryptXor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XrayZone {
    pub role: String, // shell | payload | tail | meta
    pub label: String,
    pub start: u64,
    pub end: u64,
    pub pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveEntryPreview {
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
    pub encrypted: bool,
    pub unsafe_path: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisReport {
    pub path: String,
    pub file_name: String,
    pub size: u64,
    pub kind: String,
    pub real_archive_kind: String,
    pub label: String,
    pub detail: String,
    pub is_package: bool,
    pub package_blocked: bool,
    pub extension_spoofed: bool,
    pub encrypted_hint: bool,
    pub payload_offset: u64,
    pub shell_end: u64,
    pub preps: Vec<PrepStep>,
    pub volume_info: Option<VolumeInfo>,
    pub zones: Vec<XrayZone>,
    pub preview: Vec<ArchiveEntryPreview>,
    pub preview_skipped_reason: Option<String>,
    pub mkv_attachment_count: usize,
    pub has_unsafe_entries: bool,
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "zip" => "ZIP 压缩包",
        "zip_empty" => "ZIP 空压缩包",
        "zip_spanned" => "ZIP 分卷包",
        "rar5" => "RAR5 压缩包",
        "rar4" => "RAR4 压缩包",
        "7z" => "7-Zip 压缩包",
        "gzip" => "GZIP 压缩文件",
        "bzip2" => "BZIP2 压缩文件",
        "xz" => "XZ 压缩文件",
        "zstd" => "Zstandard 压缩文件",
        "cab" => "Windows CAB 压缩包",
        "tar" => "TAR 归档包",
        "penc" => "PENC 加密包 (AES-256-GCM)",
        "openssl_enc" => "OpenSSL Salted__ 加密包",
        "aescrypt" => "AESCrypt v2 加密文件",
        "fernet_enc" => "Fernet 加密文件",
        "xor_obf" => "XOR / 按位取反混淆归档",
        "mp4_stego" => "MP4 隐写伪装",
        "mkv_stego" => "MKV 附件隐写",
        "image_stego" => "图种隐藏载荷",
        "sfx_archive" => "自解压包 (SFX)",
        "apate" => "Apate 头部置换伪装",
        "hash_stream" => "# 深度流隐藏归档",
        "package" => "成品封装包",
        _ => "未知/加密二进制流",
    }
}

fn is_archive_kind(kind: &str) -> bool {
    matches!(
        kind,
        "zip"
            | "zip_empty"
            | "zip_spanned"
            | "rar4"
            | "rar5"
            | "7z"
            | "gzip"
            | "bzip2"
            | "xz"
            | "zstd"
            | "cab"
            | "tar"
    )
}

pub fn sniff_container_head(head: &[u8]) -> &'static str {
    if let Some(a) = sniff_archive_magic(head) {
        return a;
    }
    if head.len() >= 4 && &head[..4] == b"PK\x05\x06" {
        return "zip_empty";
    }
    if head.len() >= 4 && &head[..4] == b"PK\x07\x08" {
        return "zip_spanned";
    }
    if head.len() >= 4 && &head[..4] == b"PENC" {
        return "penc";
    }
    if head.len() >= 8 && &head[..8] == b"Salted__" {
        return "openssl_enc";
    }
    if head.len() >= 4 && &head[..4] == b"AES\x02" {
        return "aescrypt";
    }
    if head.len() >= 6 && &head[..6] == b"gAAAAA" {
        return "fernet_enc";
    }
    if head.len() >= 8 && &head[..8] == b"\x89PNG\r\n\x1a\n" {
        return "png";
    }
    if head.len() >= 3 && &head[..3] == b"\xff\xd8\xff" {
        return "jpeg";
    }
    if head.len() >= 6 && (&head[..6] == b"GIF89a" || &head[..6] == b"GIF87a") {
        return "gif";
    }
    if head.len() >= 4 && &head[..4] == b"RIFF" {
        return "riff";
    }
    if head.len() >= 4 && &head[..4] == b"\x1aE\xdf\xa3" {
        return "mkv";
    }
    if head.len() >= 8 && &head[4..8] == b"ftyp" {
        return "mp4";
    }
    if head.len() >= 2 && &head[..2] == b"MZ" {
        return "pe";
    }
    "unknown"
}

fn make_zone(role: &str, label: &str, start: u64, end: u64, total: u64) -> XrayZone {
    let clamped_end = end.max(start).min(total);
    let pct = if total > 0 {
        ((clamped_end - start) as f64 / total as f64) * 100.0
    } else {
        0.0
    };
    XrayZone {
        role: role.to_string(),
        label: label.to_string(),
        start,
        end: clamped_end,
        pct: (pct * 10.0).round() / 10.0,
    }
}

fn fill_preview_for_archive(
    path: &Path,
    kind: &str,
    engines: &[EngineInfo],
    report: &mut AnalysisReport,
) {
    if kind == "zip" || kind == "zip_empty" {
        match parse_zip_entries(path) {
            Ok(entries) => {
                report.encrypted_hint = entries.iter().any(|e| e.encrypted);
                report.has_unsafe_entries = entries.iter().any(|e| e.is_zip_slip || e.is_symlink);
                let total = entries.len();
                for e in entries.into_iter().take(200) {
                    report.preview.push(ArchiveEntryPreview {
                        path: e.name,
                        size: e.uncompressed_size,
                        is_dir: e.is_dir,
                        encrypted: e.encrypted,
                        unsafe_path: e.is_zip_slip || e.is_symlink,
                    });
                }
                if total > 200 {
                    report.preview_skipped_reason = Some(format!("共 {total} 项，仅预览前 200 项"));
                }
                return;
            }
            Err(_) => {}
        }
    }
    if let Some(sz) = engines
        .iter()
        .find(|e| e.available && e.kind == EngineKind::SevenZip)
    {
        match list_archive_7z_summary(sz, path, "", kind, Duration::from_secs(3)) {
            Ok(listing) => {
                report.encrypted_hint = listing.any_encrypted;
                report.has_unsafe_entries = listing.has_unsafe_entries;
                let total = listing.total_entries;
                for it in listing.entries.into_iter().take(200) {
                    let unsafe_path = crate::unpacker::zip_fast::is_unsafe_archive_path(&it.path);
                    report.preview.push(ArchiveEntryPreview {
                        path: it.path,
                        size: it.size,
                        is_dir: it.is_folder,
                        encrypted: it.encrypted,
                        unsafe_path,
                    });
                }
                if report.preview.iter().any(|e| e.unsafe_path) {
                    report.has_unsafe_entries = true;
                }
                if listing.truncated {
                    report.preview_skipped_reason = Some(format!(
                        "共 {total} 项（已达 {MAX_TECH_LIST_ENTRIES} 项内存上限，仅缓存前 {MAX_TECH_LIST_ENTRIES} 项并预览前 200 项）"
                    ));
                } else if total > 200 {
                    report.preview_skipped_reason = Some(format!("共 {total} 项，仅预览前 200 项"));
                }
            }
            Err(e) => {
                let msg = e.to_string().to_ascii_lowercase();
                if msg.contains("wrong password") || msg.contains("encrypted") || msg.contains("password") {
                    report.encrypted_hint = true;
                    report.preview_skipped_reason = Some("文件头已加密，输入密码后可查看目录".into());
                } else {
                    report.preview_skipped_reason = Some("为避免卡顿已跳过目录预览".into());
                }
            }
        }
    }
}

/// Runs the full detection pipeline & X-Ray 3-zone analysis matching the exact priority order:
/// 1. Package extension whitelist
/// 2. Split volume discovery
/// 3. Direct archive magic (with extension spoofing flag)
/// 4. ENC container magic
/// 5. Media/PE shell (stego tail / PE overlay / MKV attachments / Apate)
/// 6. Arbitrary-header Apate
/// 7. Single-byte XOR / bitwise-NOT obfuscation
/// 8. `#` deep stream scan
pub fn analyze_file(
    path: &Path,
    settings: &UnpackSettings,
    engines: &[EngineInfo],
) -> Result<AnalysisReport, CoreError> {
    analyze_file_with_allowed_volumes(path, settings, engines, None)
}

pub fn analyze_file_with_allowed_volumes(
    path: &Path,
    settings: &UnpackSettings,
    engines: &[EngineInfo],
    allowed_volume_keys: Option<&HashSet<String>>,
) -> Result<AnalysisReport, CoreError> {
    let meta = std::fs::metadata(path)?;
    let size = meta.len();
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default();

    let mut head = vec![0u8; (size as usize).min(4096)];
    if !head.is_empty() {
        let mut f = File::open(path)?;
        let _ = f.read(&mut head)?;
    }

    let mut report = AnalysisReport {
        path: path.to_string_lossy().into_owned(),
        file_name,
        size,
        kind: "unknown".into(),
        real_archive_kind: String::new(),
        label: kind_label("unknown").into(),
        detail: String::new(),
        is_package: false,
        package_blocked: false,
        extension_spoofed: false,
        encrypted_hint: false,
        payload_offset: 0,
        shell_end: 0,
        preps: Vec::new(),
        volume_info: None,
        zones: Vec::new(),
        preview: Vec::new(),
        preview_skipped_reason: None,
        mkv_attachment_count: 0,
        has_unsafe_entries: false,
    };

    // 1. Package extension whitelist (prioritized over magic)
    if PACKAGE_EXTS.contains(&ext.as_str()) {
        report.is_package = true;
        if !settings.allow_package_unpack {
            report.kind = "package".into();
            report.package_blocked = true;
            report.label = format!("{ext} · 成品包，不自动拆包");
            report.detail = format!(
                "识别为「{ext} · 成品包，不自动拆包」，属于成品安装包/文档格式，为防止损坏默认拒绝自动解压（可手动开启强解）。"
            );
            report.zones = vec![make_zone("meta", &report.label, 0, size, size)];
            return Ok(report);
        }
    }

    // 2. Split volume discovery
    if let Some(vset) = discover_volumes_in_set(path, allowed_volume_keys) {
        let info = vset.to_info();
        report.volume_info = Some(info.clone());
        report.preps.push(PrepStep::SplitAssemble);
        let sn = sniff_container_head(&head);
        report.kind = if is_archive_kind(sn) {
            sn.into()
        } else {
            "split_volume".into()
        };
        report.real_archive_kind = if is_archive_kind(sn) { sn.into() } else { String::new() };
        report.label = if info.is_complete {
            format!("分卷压缩包 ({} 卷)", info.found_count)
        } else {
            format!("分卷包不完整 (已找到 {} 卷)", info.found_count)
        };
        report.detail = info
            .missing_message
            .clone()
            .unwrap_or_else(|| format!("已自动聚合 {} 个分卷，零拷贝重组", info.found_count));
        report.zones = vec![make_zone("payload", "分卷数据体", 0, size, size)];
        return Ok(report);
    }

    // 3. Direct archive magic (check extension spoofing)
    let sn = sniff_container_head(&head);
    if is_archive_kind(sn) {
        report.kind = sn.into();
        report.real_archive_kind = sn.into();
        report.label = kind_label(sn).into();
        if !ext.is_empty() && !ARCHIVE_EXTS.contains(&ext.as_str()) && !report.is_package {
            report.extension_spoofed = true;
            report.detail = format!("后缀伪装：表面后缀 {ext}，真实魔数为 {}", report.label);
        }
        if sn == "zip" {
            if let Some((eocd_off, end_off)) = find_zip_eocd(path) {
                report.zones.push(make_zone("payload", "ZIP 归档数据区", 0, eocd_off, size));
                report.zones.push(make_zone("tail", "EOCD 目录尾", eocd_off, end_off, size));
                if end_off < size {
                    report.zones.push(make_zone("meta", "尾部附加数据", end_off, size, size));
                }
            } else {
                report.zones.push(make_zone("payload", &report.label, 0, size, size));
            }
        } else {
            report.zones.push(make_zone("payload", &report.label, 0, size, size));
        }
        fill_preview_for_archive(path, sn, engines, &mut report);
        return Ok(report);
    }

    // 4. ENC container magic
    match sn {
        "penc" => {
            report.kind = "penc".into();
            report.label = kind_label("penc").into();
            report.encrypted_hint = true;
            report.preps.push(PrepStep::DecryptPenc);
            report.detail = "识别为 PENC v1 (AES-256-GCM) 加密容器，将使用密码字典解密".into();
            let hdr_end = size.min(38);
            let tag_start = size.saturating_sub(16).max(hdr_end);
            report.zones = vec![
                make_zone("shell", "PENC 头 / Salt / Nonce", 0, hdr_end, size),
                make_zone("payload", "AES-256-GCM 密文载荷", hdr_end, tag_start, size),
                make_zone("tail", "GCM 认证标签", tag_start, size, size),
            ];
            return Ok(report);
        }
        "openssl_enc" => {
            report.kind = "openssl_enc".into();
            report.label = kind_label("openssl_enc").into();
            report.encrypted_hint = true;
            report.preps.push(PrepStep::DecryptOpenssl);
            report.detail = "识别为 OpenSSL Salted__ 加密包（支持 PBKDF2 / EVP-SHA256 / EVP-MD5）".into();
            report.zones = vec![
                make_zone("shell", "Salted__ 头 + Salt", 0, size.min(16), size),
                make_zone("payload", "AES-CBC 密文载荷", size.min(16), size, size),
            ];
            return Ok(report);
        }
        "aescrypt" => {
            report.kind = "aescrypt".into();
            report.label = kind_label("aescrypt").into();
            report.encrypted_hint = true;
            report.preps.push(PrepStep::DecryptAesCrypt);
            report.detail = "识别为 AESCrypt v2 加密文件（兼容 pyAesCrypt）".into();
            let tail = size.saturating_sub(33);
            report.zones = vec![
                make_zone("shell", "AESCrypt 头 + 密钥校验", 0, size.min(103), size),
                make_zone("payload", "AES-256-CBC 密文区", size.min(103), tail, size),
                make_zone("tail", "HMAC-SHA256 校验尾", tail, size, size),
            ];
            return Ok(report);
        }
        "fernet_enc" => {
            report.kind = "fernet_enc".into();
            report.label = kind_label("fernet_enc").into();
            report.encrypted_hint = true;
            report.preps.push(PrepStep::DecryptFernet);
            report.detail = "识别为 Fernet Base64 加密文件".into();
            report.zones = vec![make_zone("payload", "Fernet 密文令牌", 0, size, size)];
            return Ok(report);
        }
        _ => {}
    }

    // 5. Media / PE shells (stego tail, PE overlay, MKV attachments, Apate)
    if matches!(sn, "mp4" | "jpeg" | "png" | "gif" | "riff" | "mkv" | "pe") {
        if sn == "pe" {
            if let Some((off, overlay_start, pk)) = find_pe_overlay_payload(path) {
                report.kind = "sfx_archive".into();
                report.real_archive_kind = pk.into();
                report.label = "自解压包 (SFX) 已识别".into();
                report.payload_offset = off;
                report.shell_end = overlay_start;
                report.preps.push(PrepStep::CarvePeOverlay);
                report.detail = format!(
                    "PE 可执行外壳 + 内藏 {} 载荷 @0x{off:X}",
                    kind_label(pk)
                );
                report.zones = vec![
                    make_zone("shell", "PE 可执行节区", 0, off, size),
                    make_zone("payload", &format!("SFX 载荷 · {}", kind_label(pk)), off, size, size),
                ];
                return Ok(report);
            }
        } else {
            // Check MKV attachments first if MKV container
            if sn == "mkv" {
                let atts = detect_mkv_attachments(path);
                if !atts.is_empty() {
                    report.kind = "mkv_stego".into();
                    report.label = "MKV 附件隐写已识别".into();
                    report.mkv_attachment_count = atts.len();
                    report.preps.push(PrepStep::MkvExtract);
                    report.detail = format!("检测到 {} 个内嵌 MKV 附件，将调用 mkvextract 提取", atts.len());
                    report.zones = vec![
                        make_zone("shell", "MKV 媒体轨道", 0, size / 2, size),
                        make_zone("payload", "内嵌 Attachments", size / 2, size, size),
                    ];
                    return Ok(report);
                }
            }
            let end = logical_end(path, &head, size, sn);
            if end < size {
                if let Some((off, pk)) = find_appended_payload(path, end, false) {
                    let (kind_str, label_str) = if sn == "mp4" {
                        ("mp4_stego", "隐写者 MP4 伪装已识别")
                    } else if sn == "mkv" {
                        ("mkv_stego", "MKV 尾部隐写已识别")
                    } else {
                        ("image_stego", "图种隐藏载荷已识别")
                    };
                    report.kind = kind_str.into();
                    report.real_archive_kind = pk.into();
                    report.label = label_str.into();
                    report.payload_offset = off;
                    report.shell_end = end;
                    report.preps.push(PrepStep::CarveTail);
                    report.detail = format!(
                        "外壳 {} 结束于 0x{end:X}，内藏 {} @0x{off:X}",
                        sn.to_ascii_uppercase(),
                        kind_label(pk)
                    );
                    report.zones = vec![
                        make_zone("shell", &format!("{} 媒体外壳", sn.to_ascii_uppercase()), 0, off, size),
                        make_zone("payload", &format!("隐藏载荷 · {}", kind_label(pk)), off, size, size),
                    ];
                    return Ok(report);
                }
            }
        }
    }

    // 6. Apate header-swap restoration
    if let Some(ap) = find_apate_payload(path) {
        let tail_start = size.saturating_sub(8 + ap.orig_header_len);
        report.kind = "apate".into();
        report.real_archive_kind = ap.real_kind.clone();
        report.label = "Apate 头部置换伪装已识别".into();
        report.payload_offset = ap.payload_offset;
        report.shell_end = ap.fake_header_len;
        report.preps.push(PrepStep::ApateRestore);
        report.detail = format!(
            "伪装头 {} B，真身 {}",
            ap.fake_header_len,
            kind_label(&ap.real_kind)
        );
        report.zones = vec![
            make_zone("shell", "Apate 伪装头", 0, ap.fake_header_len, size),
            make_zone("payload", &format!("主体载荷 · {}", kind_label(&ap.real_kind)), ap.fake_header_len, tail_start, size),
            make_zone("tail", "逆序原头 + 长度尾", tail_start, size, size),
        ];
        return Ok(report);
    }

    // 7. Single-byte XOR / bitwise-NOT obfuscation
    if let Some(xor) = detect_xor_obfuscation(path) {
        report.kind = "xor_obf".into();
        report.real_archive_kind = xor.real_kind.clone();
        report.label = if xor.is_bitwise_not {
            "按位取反混淆归档已识别".into()
        } else {
            format!("单字节 XOR (0x{:02X}) 混淆归档已识别", xor.key)
        };
        report.preps.push(PrepStep::DecryptXor);
        report.detail = format!("还原后真身：{}", kind_label(&xor.real_kind));
        report.zones = vec![make_zone("payload", &report.label, 0, size, size)];
        return Ok(report);
    }

    // 8. Deep stream scan (`#` mode fallback)
    if let Some((off, pk)) = find_appended_payload(path, 1024, true) {
        report.kind = "hash_stream".into();
        report.real_archive_kind = pk.into();
        report.label = "# 模式隐藏归档已识别".into();
        report.payload_offset = off;
        report.shell_end = off;
        report.preps.push(PrepStep::CarveStream);
        report.detail = format!("深度流扫描命中 {} @0x{off:X}", kind_label(pk));
        report.zones = vec![
            make_zone("shell", "前导填充/混淆区", 0, off, size),
            make_zone("payload", &format!("内嵌载荷 · {}", kind_label(pk)), off, size, size),
        ];
        return Ok(report);
    }

    report.zones = vec![make_zone("meta", "未识别二进制流", 0, size, size)];
    Ok(report)
}
