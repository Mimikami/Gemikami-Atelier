use crate::CoreError;
use okm_protocol::{PackerKind, PeArch};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct PeInfo {
    pub arch: PeArch,
    pub is_dotnet: bool,
    pub packer: PackerKind,
    pub time_date_stamp: u32,
    pub sections: Vec<String>,
}

fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    buf.get(off..off + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    buf.get(off..off + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

pub fn sha256_file(path: &Path) -> Result<String, CoreError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn sha256_str(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn inspect_pe(path: &Path) -> Result<PeInfo, CoreError> {
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let mut hdr = vec![0u8; (file_len as usize).min(64 * 1024)];
    file.read_exact(&mut hdr)?;

    if hdr.len() < 0x40 || &hdr[0..2] != b"MZ" {
        return Err(CoreError::InvalidConfig(format!(
            "not a valid PE executable (missing MZ): {}",
            path.display()
        )));
    }

    let pe_off = read_u32_le(&hdr, 0x3C).unwrap_or(0) as usize;
    if pe_off + 24 > hdr.len() || &hdr[pe_off..pe_off + 4] != b"PE\0\0" {
        return Err(CoreError::InvalidConfig(format!(
            "not a valid PE executable (missing PE signature): {}",
            path.display()
        )));
    }

    let coff_off = pe_off + 4;
    let machine = read_u16_le(&hdr, coff_off).unwrap_or(0);
    let num_sections = read_u16_le(&hdr, coff_off + 2).unwrap_or(0) as usize;
    let time_date_stamp = read_u32_le(&hdr, coff_off + 4).unwrap_or(0);
    let opt_size = read_u16_le(&hdr, coff_off + 16).unwrap_or(0) as usize;

    let arch = match machine {
        0x014C => PeArch::X86,
        0x8664 => PeArch::X64,
        0xAA64 => PeArch::Arm64,
        _ => PeArch::Unknown,
    };

    let opt_off = coff_off + 20;
    let mut is_dotnet = false;
    if opt_size >= 2 && opt_off + opt_size <= hdr.len() {
        let magic = read_u16_le(&hdr, opt_off).unwrap_or(0);
        // Data Directory #14 (CLR Runtime Header) is at offset 208 (PE32) or 224 (PE32+) from opt_off
        let clr_dir_rel = match magic {
            0x10B => Some(96 + 14 * 8),
            0x20B => Some(112 + 14 * 8),
            _ => None,
        };
        if let Some(rel) = clr_dir_rel {
            if rel + 8 <= opt_size {
                let clr_rva = read_u32_le(&hdr, opt_off + rel).unwrap_or(0);
                let clr_sz = read_u32_le(&hdr, opt_off + rel + 4).unwrap_or(0);
                is_dotnet = clr_rva != 0 && clr_sz != 0;
            }
        }
    }

    let sec_table_off = opt_off + opt_size;
    let max_sections = num_sections.min(64);
    let mut sections = Vec::with_capacity(max_sections);
    for i in 0..max_sections {
        let s_off = sec_table_off + i * 40;
        if s_off + 8 > hdr.len() {
            break;
        }
        let raw_name = &hdr[s_off..s_off + 8];
        let end = raw_name.iter().position(|&b| b == 0).unwrap_or(8);
        let name = String::from_utf8_lossy(&raw_name[..end]).to_string();
        sections.push(name);
    }

    let mut packer = detect_packer_from_sections(&sections);

    // Enigma Virtual Box often appends an overlay trailer ("EVB" / "Enigma Virtual Box")
    if packer == PackerKind::None && file_len > 64 {
        let tail_len = (file_len as usize).min(256 * 1024);
        let mut tail = vec![0u8; tail_len];
        file.seek(SeekFrom::End(-(tail_len as i64)))?;
        file.read_exact(&mut tail)?;
        if contains_bytes(&tail, b"Enigma Virtual Box")
            || contains_bytes(&tail, b"EVB\0")
        {
            packer = PackerKind::EnigmaVirtualBox;
        }
    }

    Ok(PeInfo {
        arch,
        is_dotnet,
        packer,
        time_date_stamp,
        sections,
    })
}

fn detect_packer_from_sections(sections: &[String]) -> PackerKind {
    for s in sections {
        let lower = s.to_ascii_lowercase();
        if lower.contains("enigma") {
            return PackerKind::EnigmaVirtualBox;
        }
        if lower.starts_with("upx") || lower == ".upx" {
            return PackerKind::Upx;
        }
        if lower == ".aspack" || lower == ".adata" {
            return PackerKind::Aspack;
        }
        if lower.starts_with(".vmp") {
            return PackerKind::VmProtect;
        }
        if lower.contains("themida") {
            return PackerKind::Themida;
        }
    }
    PackerKind::None
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}
