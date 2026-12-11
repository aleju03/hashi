// a running Etterna on Windows: found by its process name, its build told by the PDB id in the
// executable's debug directory, read through ReadProcessMemory as osu! is

use super::pe::pdb_id;
use super::{Layout, Memory, BUILDS};
use crate::osu::win;
use std::path::PathBuf;

pub struct Process {
    pub pid: u32,
    pub exe: PathBuf,
    pub base: u64,
    pub layout: &'static Layout,
    target: win::Target,
}

impl Memory for Process {
    fn read(&self, addr: u64, buf: &mut [u8]) -> Option<()> {
        if buf.is_empty() {
            return Some(());
        }
        win::read_exact_at64(self.target.handle(), addr, buf).ok()
    }
}

impl Process {
    // an open handle keeps an exited process's entry, but no memory to read
    pub fn alive(&self) -> bool {
        self.u64(self.base).is_some()
    }
}

#[derive(Debug)]
pub enum AttachError {
    NotRunning,
    // the build's id and where it runs from
    UnknownBuild(String, PathBuf),
    NoAccess,
}

const EXE: &str = "Etterna.exe";

pub fn attach() -> Result<Process, AttachError> {
    let found = win::list_processes(|n| n.eq_ignore_ascii_case(EXE)).map_err(|_| AttachError::NotRunning)?;
    let (pid, _) = found.into_iter().next().ok_or(AttachError::NotRunning)?;
    let target = win::open_target(pid, PathBuf::from(EXE), win::PE_MACHINE_AMD64).map_err(|_| AttachError::NoAccess)?;
    let exe = win::live_image_path(target.handle(), pid).ok_or(AttachError::NoAccess)?;
    let id = pdb_id(&exe).unwrap_or_default();
    let layout = BUILDS.iter().find(|b| b.build_id == id).ok_or_else(|| AttachError::UnknownBuild(id, exe.clone()))?;
    let base = win::module_list(pid)
        .map_err(|_| AttachError::NoAccess)?
        .into_iter()
        .find(|(_, name)| name.eq_ignore_ascii_case(EXE))
        .map(|(base, _)| base)
        .ok_or(AttachError::NoAccess)?;
    let process = Process { pid, exe, base, layout, target };
    process.u64(base).ok_or(AttachError::NoAccess)?;
    Ok(process)
}
