// a running Etterna on Linux: found by /proc, its build told by the ELF build id, read with
// process_vm_readv (which needs cap_sys_ptrace, as for osu!)

use super::{Layout, Memory, BUILDS};
use std::path::{Path, PathBuf};

pub struct Process {
    pub pid: i32,
    pub exe: PathBuf,
    pub base: u64,
    pub layout: &'static Layout,
}

impl Process {
    pub fn alive(&self) -> bool {
        Path::new(&format!("/proc/{}", self.pid)).exists()
    }
}

impl Memory for Process {
    fn read(&self, addr: u64, buf: &mut [u8]) -> Option<()> {
        if buf.is_empty() {
            return Some(());
        }
        let local = libc::iovec { iov_base: buf.as_mut_ptr().cast(), iov_len: buf.len() };
        let remote = libc::iovec { iov_base: addr as usize as *mut libc::c_void, iov_len: buf.len() };
        // SAFETY: local covers buf, remote is only an address in the other process, which the kernel checks
        let got = unsafe { libc::process_vm_readv(self.pid, &local, 1, &remote, 1, 0) };
        (got >= 0 && got as usize == buf.len()).then_some(())
    }
}

#[derive(Debug)]
pub enum AttachError {
    NotRunning,
    // the build's id and where it runs from
    UnknownBuild(String, PathBuf),
    NoAccess,
}

pub fn attach() -> Result<Process, AttachError> {
    let pid = find_pid().ok_or(AttachError::NotRunning)?;
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).map_err(|_| AttachError::NoAccess)?;
    let id = build_id(&exe).unwrap_or_default();
    let layout = BUILDS.iter().find(|b| b.build_id == id).ok_or_else(|| AttachError::UnknownBuild(id, exe.clone()))?;
    let base = image_base(pid, &exe).ok_or(AttachError::NoAccess)?;
    let process = Process { pid, exe, base, layout };
    process.u64(base).ok_or(AttachError::NoAccess)?;
    Ok(process)
}

fn find_pid() -> Option<i32> {
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
        let pid: i32 = e.file_name().to_str()?.parse().ok()?;
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        (comm.trim_end() == "Etterna").then_some(pid)
    })
}

// the lowest mapping of the executable: a PIE's load address, which the globals' offsets start from
fn image_base(pid: i32, exe: &Path) -> Option<u64> {
    let maps = std::fs::read_to_string(format!("/proc/{pid}/maps")).ok()?;
    let exe = exe.to_str()?;
    maps.lines()
        .filter(|l| l.ends_with(exe))
        .filter_map(|l| u64::from_str_radix(l.split('-').next()?, 16).ok())
        .min()
}

// the GNU build id note, found through the program headers
fn build_id(path: &Path) -> Option<String> {
    let f = std::fs::read(path).ok()?;
    let u16_at = |o: usize| Some(u16::from_le_bytes(f.get(o..o + 2)?.try_into().ok()?));
    let u32_at = |o: usize| Some(u32::from_le_bytes(f.get(o..o + 4)?.try_into().ok()?));
    let u64_at = |o: usize| Some(u64::from_le_bytes(f.get(o..o + 8)?.try_into().ok()?));
    if f.get(..5)? != b"\x7fELF\x02" {
        return None;
    }
    let phoff = u64_at(0x20)? as usize;
    let phentsize = u16_at(0x36)? as usize;
    let phnum = u16_at(0x38)? as usize;
    for i in 0..phnum {
        let ph = phoff + i * phentsize;
        if u32_at(ph)? != 4 {
            continue; // PT_NOTE
        }
        let (mut at, end) = (u64_at(ph + 8)? as usize, (u64_at(ph + 8)? + u64_at(ph + 32)?) as usize);
        while at + 12 <= end {
            let namesz = u32_at(at)? as usize;
            let descsz = u32_at(at + 4)? as usize;
            let kind = u32_at(at + 8)?;
            let name = at + 12;
            let desc = name + namesz.div_ceil(4) * 4;
            if kind == 3 && f.get(name..name + namesz)? == b"GNU\0" {
                return Some(f.get(desc..desc + descsz)?.iter().map(|b| format!("{b:02x}")).collect());
            }
            at = desc + descsz.div_ceil(4) * 4;
        }
    }
    None
}
