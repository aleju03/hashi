// the id a Windows build is known by, read from its executable

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

// the CodeView record's GUID and age, as hex: what tells one build from another. Read through the
// headers so only a few hundred bytes of the executable are read
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn pdb_id(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut at = |pos: u64, len: usize| -> Option<Vec<u8>> {
        let mut buf = vec![0u8; len];
        f.seek(SeekFrom::Start(pos)).ok()?;
        f.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    let u16_of = |b: &[u8], o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
    let u32_of = |b: &[u8], o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let dos = at(0, 64)?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let pe = u32_of(&dos, 0x3c) as u64;
    let head = at(pe, 24)?;
    if &head[..4] != b"PE\0\0" {
        return None;
    }
    let sections = u16_of(&head, 6) as usize;
    let optional_size = u16_of(&head, 20) as usize;
    let optional = at(pe + 24, optional_size)?;
    // PE32+: the data directories start at 112, the debug directory is the seventh
    if u16_of(&optional, 0) != 0x20b || optional.len() < 112 + 7 * 8 {
        return None;
    }
    let (debug_rva, debug_size) = (u32_of(&optional, 112 + 6 * 8), u32_of(&optional, 112 + 6 * 8 + 4));
    let table = at(pe + 24 + optional_size as u64, sections * 40)?;
    let file_offset = |rva: u32| {
        (0..sections).find_map(|i| {
            let s = &table[i * 40..i * 40 + 40];
            let (vaddr, vsize, raw) = (u32_of(s, 12), u32_of(s, 8).max(u32_of(s, 16)), u32_of(s, 20));
            (rva >= vaddr && rva < vaddr + vsize).then(|| (rva - vaddr + raw) as u64)
        })
    };
    let dir = at(file_offset(debug_rva)?, debug_size.min(28 * 16) as usize)?;
    dir.chunks_exact(28).find_map(|entry| {
        // IMAGE_DEBUG_TYPE_CODEVIEW
        if u32_of(entry, 12) != 2 {
            return None;
        }
        let record = at(u32_of(entry, 24) as u64, 24)?;
        if &record[..4] != b"RSDS" {
            return None;
        }
        let g = &record[4..20];
        // the GUID as it's written out: its first three fields little-endian
        let guid: String = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15].iter().map(|&i| format!("{:02x}", g[i])).collect();
        Some(format!("{guid}{:x}", u32_of(&record, 20)))
    })
}

#[cfg(test)]
mod tests {
    // HASHI_ETTERNA_EXE: a Windows Etterna.exe, whose id should be one BUILDS knows
    #[test]
    #[ignore]
    fn reads_a_build_id() {
        let exe = std::env::var("HASHI_ETTERNA_EXE").unwrap();
        let id = super::pdb_id(std::path::Path::new(&exe)).unwrap();
        assert!(crate::etterna::BUILDS.iter().any(|b| b.build_id == id), "{id}");
    }
}
