//! Reads /proc/self/mountinfo (see proc_pid_mountinfo(5)).

use super::{Drive, Kind, Room};
use std::ffi::{CString, OsString};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

pub fn drives() -> io::Result<Vec<Drive>> {
    Ok(parse(&std::fs::read("/proc/self/mountinfo")?))
}

pub fn room(path: &Path) -> io::Result<Room> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: a plain struct, which the call fills if it succeeds.
    let mut found: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: the path ends with a zero.
    if unsafe { libc::statfs(path.as_ptr(), &mut found) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let block = found.f_frsize as u64;
    let bytes = |blocks: u64| blocks.saturating_mul(block);
    Ok(Room { free: bytes(found.f_bavail as u64), total: bytes(found.f_blocks as u64) })
}

/// Notices when something is mounted or unmounted. The system flags the open
/// table as changed, so asking costs next to nothing.
pub struct Watcher(std::fs::File);

impl Watcher {
    pub fn new() -> io::Result<Watcher> {
        Ok(Watcher(std::fs::File::open("/proc/self/mountinfo")?))
    }

    /// The new list, if it changed since the last question.
    pub fn changed(&mut self) -> io::Result<Option<super::Volumes>> {
        let mut poll = libc::pollfd { fd: self.0.as_raw_fd(), events: libc::POLLPRI, revents: 0 };
        // SAFETY: one valid entry, and a wait of zero.
        if unsafe { libc::poll(&mut poll, 1, 0) } < 0 {
            return Err(io::Error::last_os_error());
        }
        if poll.revents & (libc::POLLPRI | libc::POLLERR) == 0 {
            return Ok(None);
        }
        super::Volumes::current().map(Some)
    }
}

fn parse(table: &[u8]) -> Vec<Drive> {
    table
        .split(|&b| b == b'\n')
        .filter_map(|line| {
            let mut fields = line.split(|&b| b == b' ');
            let path = unescape(fields.nth(4)?);
            // Optional fields end at a lone dash.
            fields.by_ref().find(|f| *f == b"-")?;
            let fs = String::from_utf8_lossy(fields.next()?).into_owned();
            let source = String::from_utf8_lossy(&unescape(fields.next()?)).into_owned();
            Some(Drive { path: OsString::from_vec(path).into(), kind: kind(&fs, &source), source })
        })
        .collect()
}

/// Spaces and a few other bytes are written as three octal digits.
fn unescape(field: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len());
    let mut at = 0;
    while at < field.len() {
        let code = field.get(at + 1..at + 4).filter(|_| field[at] == b'\\');
        match code.and_then(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 8).ok()) {
            Some(byte) => {
                out.push(byte);
                at += 4;
            }
            None => {
                out.push(field[at]);
                at += 1;
            }
        }
    }
    out
}

fn kind(fs: &str, source: &str) -> Kind {
    match fs {
        "proc" | "sysfs" | "tmpfs" | "devtmpfs" | "devpts" | "ramfs" | "cgroup" | "cgroup2"
        | "securityfs" | "debugfs" | "tracefs" | "configfs" | "fusectl" | "pstore" | "bpf"
        | "mqueue" | "hugetlbfs" | "binfmt_misc" | "nsfs" | "rpc_pipefs" | "efivarfs"
        | "selinuxfs" | "nfsd" | "squashfs" | "fuse.lxcfs" | "fuse.portal" | "fuse.snapfuse" => {
            Kind::System
        }
        "overlay" | "aufs" | "zfs" | "btrfs" | "bcachefs" | "fuseblk" => Kind::Local,
        // Programs behind FUSE can put anything here, sshfs and cloud drives included.
        fs if fs.starts_with("fuse") => Kind::Network,
        _ if source.starts_with("/dev/") => Kind::Local,
        // NFS, SMB, automounts, shared folders of virtual machines, and anything
        // unknown. A wrong guess here costs one extra pick, not a surprise scan.
        _ => Kind::Network,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_mounts_into_kinds() {
        let table = br"22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw
23 22 0:5 / /proc rw - proc proc rw
24 22 0:40 / /mnt/edit\040share rw shared:2 master:1 - cifs //nas.example/edit\040share rw
25 22 0:41 / /mnt/nfs rw - nfs4 nas.example:/export rw
26 22 0:42 / /home/sam/remote rw - fuse.sshfs sam@example: rw
27 22 0:43 / /net rw - autofs auto.net rw
28 22 8:17 / /media/usb rw - fuseblk /dev/sdb1 rw
29 22 0:44 / /tank rw - zfs tank rw
30 22 0:45 / /run/x rw - fuse.newthing /dev/fuse rw
";
        let kinds: Vec<_> = parse(table).into_iter().map(|d| d.kind).collect();
        use Kind::*;
        assert_eq!(
            kinds,
            [Local, System, Network, Network, Network, Network, Local, Local, Network]
        );
        assert_eq!(parse(table)[2].path, Path::new("/mnt/edit share"));
        assert_eq!(parse(table)[2].source, "//nas.example/edit share");
    }

    #[test]
    fn odd_lines_are_ignored() {
        assert_eq!(parse(b"\ngarbage\n1 2 3 4 /x rw - \n"), []);
    }
}
