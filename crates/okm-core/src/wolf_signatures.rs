use crate::pe::{inspect_pe, sha256_file};
use crate::CoreError;
use okm_protocol::{PackerKind, PeArch};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AobPatternDef {
    pub aob: String,
    pub offset: i32,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WolfOffsets {
    pub sys_db: String,
    pub user_db: String,
    pub c_data_base: String,
    pub gold_var_index: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct WolfDbLayout {
    pub types_offset: Option<String>,
    pub project_types_offset: Option<String>,
    pub type_stride: Option<String>,
    pub row_stride: Option<String>,
    pub project_type_stride: Option<String>,
    pub type_name_offset: Option<String>,
    pub data_names_offset: Option<String>,
    pub field_names_offset: Option<String>,
    pub common_vars_offset: Option<String>,
    pub string_vars_offset: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WolfSignatureFile {
    pub schema_version: u32,
    pub engine: String,
    pub target_version: String,
    pub pe_timestamp: Option<String>,
    pub patterns: HashMap<String, AobPatternDef>,
    #[serde(default)]
    pub db_layout: Option<WolfDbLayout>,
    pub offsets: WolfOffsets,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAob {
    pub bytes: Vec<u8>,
    pub mask: Vec<bool>,
}

pub fn parse_aob(pattern: &str) -> Result<ParsedAob, CoreError> {
    let mut bytes = Vec::new();
    let mut mask = Vec::new();
    for tok in pattern.split_whitespace() {
        if tok == "?" || tok == "??" {
            bytes.push(0);
            mask.push(false);
        } else {
            let b = u8::from_str_radix(tok, 16).map_err(|_| {
                CoreError::InvalidConfig(format!("invalid AOB hex token: {tok}"))
            })?;
            bytes.push(b);
            mask.push(true);
        }
    }
    if bytes.is_empty() {
        return Err(CoreError::InvalidConfig("empty AOB pattern".into()));
    }
    Ok(ParsedAob { bytes, mask })
}

pub fn scan_aob(haystack: &[u8], pattern: &ParsedAob) -> Option<usize> {
    let plen = pattern.bytes.len();
    if plen == 0 || haystack.len() < plen {
        return None;
    }
    'outer: for i in 0..=(haystack.len() - plen) {
        for j in 0..plen {
            if pattern.mask[j] && haystack[i + j] != pattern.bytes[j] {
                continue 'outer;
            }
        }
        return Some(i);
    }
    None
}

pub fn load_wolf_signatures(dir: &Path) -> Result<Vec<WolfSignatureFile>, CoreError> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if p.file_name().and_then(|s| s.to_str()) == Some("schema.json") {
            continue;
        }
        let raw = fs::read_to_string(&p)?;
        let sig: WolfSignatureFile = serde_json::from_str(&raw)?;
        if sig.schema_version == 1 && sig.engine == "wolf-rpg" {
            // Validate all patterns parse cleanly
            for pat in sig.patterns.values() {
                parse_aob(&pat.aob)?;
            }
            out.push(sig);
        }
    }
    out.sort_by(|a, b| a.target_version.cmp(&b.target_version));
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WolfPatternHit {
    pub name: String,
    pub file_offset: usize,
    pub kind: String,
    pub resolved_operand: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WolfProbeReport {
    pub exe_path: String,
    pub sha256: String,
    pub arch: PeArch,
    pub pe_timestamp_hex: String,
    pub packer: PackerKind,
    pub version_hints: Vec<String>,
    pub matched_signature: Option<String>,
    pub pattern_hits: Vec<WolfPatternHit>,
    pub suggested_template_json: Option<String>,
}

fn push_wolf_hint(hints: &mut Vec<String>, s: &str) {
    const MARKERS: &[&str] = &["WOLF RPG", "WolfRPG", "DxLib", "GuruGuruSMF", "Ver 2.", "Ver 3."];
    let trimmed = s.trim();
    if trimmed.len() < 4 || trimmed.len() > 120 || hints.len() >= 10 {
        return;
    }
    if MARKERS.iter().any(|m| trimmed.contains(m)) && !hints.iter().any(|h| h == trimmed) {
        hints.push(trimmed.to_string());
    }
}

pub fn extract_wolf_version_hints(bytes: &[u8]) -> Vec<String> {
    let mut hints = Vec::new();

    let mut cur = String::new();
    for &b in bytes {
        if (0x20..=0x7E).contains(&b) {
            cur.push(b as char);
        } else {
            if cur.len() >= 4 {
                push_wolf_hint(&mut hints, &cur);
            }
            cur.clear();
        }
    }
    if cur.len() >= 4 {
        push_wolf_hint(&mut hints, &cur);
    }

    if hints.len() < 10 && bytes.len() >= 8 {
        let mut wcur = String::new();
        for chunk in bytes.chunks_exact(2) {
            if (0x20..=0x7E).contains(&chunk[0]) && chunk[1] == 0 {
                wcur.push(chunk[0] as char);
            } else {
                if wcur.len() >= 4 {
                    push_wolf_hint(&mut hints, &wcur);
                }
                wcur.clear();
            }
        }
        if wcur.len() >= 4 {
            push_wolf_hint(&mut hints, &wcur);
        }
    }

    hints
}

pub fn resolve_pattern_operand(bytes: &[u8], hit_offset: usize, def: &AobPatternDef) -> Option<u64> {
    let target_off = hit_offset as i64 + def.offset as i64;
    if target_off < 0 {
        return None;
    }
    let idx = target_off as usize;
    match def.kind.as_str() {
        "direct" => Some(idx as u64),
        "deref32" => {
            let slice = bytes.get(idx..idx + 4)?;
            Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]) as u64)
        }
        "rel32" => {
            let slice = bytes.get(idx..idx + 4)?;
            let rel = i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]);
            let dest = target_off + 4 + rel as i64;
            u64::try_from(dest).ok()
        }
        _ => None,
    }
}

pub fn scan_universal_wolf3_dbs(bytes: &[u8]) -> Option<(usize, u32, u32, u32)> {
    if bytes.len() < 30 {
        return None;
    }
    for i in 0..=bytes.len() - 30 {
        if bytes[i] == 0xC7
            && bytes[i + 1] == 0x05
            && bytes[i + 10] == 0xC7
            && bytes[i + 11] == 0x05
            && bytes[i + 20] == 0xC7
            && bytes[i + 21] == 0x05
        {
            let dst1 = u32::from_le_bytes([bytes[i + 2], bytes[i + 3], bytes[i + 4], bytes[i + 5]]);
            let imm1 = u32::from_le_bytes([bytes[i + 6], bytes[i + 7], bytes[i + 8], bytes[i + 9]]);
            if dst1 == imm1.wrapping_add(0x10) && imm1 > 0x0040_0000 && imm1 < 0x1000_0000 {
                let dst2 = u32::from_le_bytes([bytes[i + 12], bytes[i + 13], bytes[i + 14], bytes[i + 15]]);
                let imm2 = u32::from_le_bytes([bytes[i + 16], bytes[i + 17], bytes[i + 18], bytes[i + 19]]);
                let dst3 = u32::from_le_bytes([bytes[i + 22], bytes[i + 23], bytes[i + 24], bytes[i + 25]]);
                let imm3 = u32::from_le_bytes([bytes[i + 26], bytes[i + 27], bytes[i + 28], bytes[i + 29]]);
                if dst2 == imm1.wrapping_add(0x08) && dst3 == imm1.wrapping_add(0x0C) {
                    return Some((i, imm2, imm3, imm1)); // (offset, sysDb, userDb, cDataBase)
                }
            }
        }
    }
    None
}

pub fn probe_wolf_executable(exe_path: &Path, sig_dir: &Path) -> Result<WolfProbeReport, CoreError> {
    let pe = inspect_pe(exe_path)?;
    let sha256 = sha256_file(exe_path)?;
    let pe_timestamp_hex = format!("0x{:08X}", pe.time_date_stamp);

    let mut file = File::open(exe_path)?;
    let mut bytes = Vec::new();
    const MAX_READ: u64 = 64 * 1024 * 1024;
    file.by_ref().take(MAX_READ).read_to_end(&mut bytes)?;

    let version_hints = extract_wolf_version_hints(&bytes);
    let sigs = load_wolf_signatures(sig_dir)?;

    let mut best: Option<(usize, bool, String, Vec<WolfPatternHit>)> = None;
    for sig in sigs {
        let ts_match = sig
            .pe_timestamp
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case(&pe_timestamp_hex));

        let mut hits = Vec::new();
        let mut pat_names: Vec<&String> = sig.patterns.keys().collect();
        pat_names.sort();
        for name in pat_names {
            let def = &sig.patterns[name];
            if let Ok(parsed) = parse_aob(&def.aob) {
                if let Some(off) = scan_aob(&bytes, &parsed) {
                    hits.push(WolfPatternHit {
                        name: name.clone(),
                        file_offset: off,
                        kind: def.kind.clone(),
                        resolved_operand: resolve_pattern_operand(&bytes, off, def),
                    });
                }
            }
        }

        if hits.len() < 2 && !(hits.len() >= 1 && ts_match) {
            continue;
        }
        let replace = match &best {
            None => true,
            Some((best_cnt, best_ts, _, _)) => {
                hits.len() > *best_cnt || (hits.len() == *best_cnt && ts_match && !*best_ts)
            }
        };
        if replace {
            best = Some((hits.len(), ts_match, sig.target_version, hits));
        }
    }

    let (matched_signature, pattern_hits, suggested_template_json) = match best {
        Some((_, _, ver, hits)) => (Some(ver), hits, None),
        None => {
            if let Some((off, sys_db, user_db, cdata_db)) = scan_universal_wolf3_dbs(&bytes) {
                let mut auto_hits = vec![
                    WolfPatternHit {
                        name: "sysDbPtr".to_string(),
                        file_offset: off + 16,
                        kind: "deref32".to_string(),
                        resolved_operand: Some(sys_db as u64),
                    },
                    WolfPatternHit {
                        name: "userDbPtr".to_string(),
                        file_offset: off + 26,
                        kind: "deref32".to_string(),
                        resolved_operand: Some(user_db as u64),
                    },
                    WolfPatternHit {
                        name: "cDataBasePtr".to_string(),
                        file_offset: off + 6,
                        kind: "deref32".to_string(),
                        resolved_operand: Some(cdata_db as u64),
                    },
                ];
                if let Ok(vm_pat) = parse_aob("68 40 54 89 00 B9 ?? ?? ?? ?? E8") {
                    if let Some(vm_off) = scan_aob(&bytes, &vm_pat) {
                        if vm_off + 10 <= bytes.len() {
                            let vm_addr = u32::from_le_bytes([
                                bytes[vm_off + 6],
                                bytes[vm_off + 7],
                                bytes[vm_off + 8],
                                bytes[vm_off + 9],
                            ]);
                            auto_hits.push(WolfPatternHit {
                                name: "varMgrPtr".to_string(),
                                file_offset: vm_off,
                                kind: "deref32".to_string(),
                                resolved_operand: Some(vm_addr as u64),
                            });
                        }
                    }
                }
                (Some("3.x-auto".to_string()), auto_hits, None)
            } else {
                let hint_ver = version_hints
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "unknown".to_string());
                let tmpl = serde_json::json!({
                    "schemaVersion": 1,
                    "engine": "wolf-rpg",
                    "targetVersion": hint_ver,
                    "peTimestamp": pe_timestamp_hex,
                    "patterns": {
                        "mainLoopTick": { "aob": "??", "offset": 0, "type": "direct" },
                        "dbManagerPtr": { "aob": "??", "offset": 0, "type": "deref32" },
                        "commonVarsBase": { "aob": "??", "offset": 0, "type": "deref32" }
                    },
                    "offsets": {
                        "sysDb": "0x18",
                        "userDb": "0x1C",
                        "cDataBase": "0x20",
                        "goldVarIndex": 0
                    }
                });
                (
                    None,
                    Vec::new(),
                    Some(serde_json::to_string_pretty(&tmpl)?),
                )
            }
        }
    };

    Ok(WolfProbeReport {
        exe_path: exe_path.to_string_lossy().into_owned(),
        sha256,
        arch: pe.arch,
        pe_timestamp_hex,
        packer: pe.packer,
        version_hints,
        matched_signature,
        pattern_hits,
        suggested_template_json,
    })
}
