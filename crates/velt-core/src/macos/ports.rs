//! TCP/UDP listening port enumeration via native libproc per-process socket descriptors.

use crate::{CoreError, ProcessSample};
use std::collections::{BTreeSet, HashMap};
use std::net::{Ipv4Addr, Ipv6Addr};

pub use crate::macos::models::{ListeningPort, PortProtocol};

const PROC_PIDFDSOCKETINFO: libc::c_int = 3;
const SOCKET_FDINFO_SIZE: usize = 792;
const OFF_PFI: usize = 0;
const OFF_PROTOCOL: usize = 24 + 156;
const OFF_KIND: usize = 24 + 232;
const OFF_IN_SOCK: usize = 24 + 240;
const OFF_IN_FPORT: usize = OFF_IN_SOCK;
const OFF_IN_LPORT: usize = OFF_IN_SOCK + 4;
const OFF_IN_VFLAG: usize = OFF_IN_SOCK + 24;
const OFF_IN_LADDR: usize = OFF_IN_SOCK + 48;
const OFF_TCP_STATE: usize = OFF_IN_SOCK + 80;

#[repr(C, align(8))]
struct SocketBuffer {
    bytes: [u8; SOCKET_FDINFO_SIZE],
}

impl SocketBuffer {
    fn zeroed() -> Self {
        Self {
            bytes: [0u8; SOCKET_FDINFO_SIZE],
        }
    }
    fn i32_at(&self, offset: usize) -> i32 {
        unsafe { std::ptr::read_unaligned(self.bytes.as_ptr().add(offset) as *const i32) }
    }
    fn u8_at(&self, offset: usize) -> u8 {
        self.bytes[offset]
    }
}

pub(crate) fn list_process_fds(pid: u32) -> Vec<libc::proc_fdinfo> {
    if pid == 0 || pid > i32::MAX as u32 {
        return Vec::new();
    }
    unsafe {
        let needed = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDLISTFDS,
            0,
            std::ptr::null_mut(),
            0,
        );
        if needed <= 0 || needed > 16 * 1024 * 1024 {
            return Vec::new();
        }
        let mut buf = vec![0u8; needed as usize + 1024];
        let got = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDLISTFDS,
            0,
            buf.as_mut_ptr().cast(),
            buf.len() as i32,
        );
        if got <= 0 {
            return Vec::new();
        }
        let stride = std::mem::size_of::<libc::proc_fdinfo>();
        let count = (got as usize / stride).min(1_048_576);
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            out.push(std::ptr::read_unaligned(
                buf.as_ptr().add(i * stride) as *const libc::proc_fdinfo
            ));
        }
        out
    }
}

pub(crate) fn socket_ports_for_pid(
    pid: u32,
) -> Vec<(PortProtocol, String, u16, &'static str, i32)> {
    let mut out = Vec::new();
    for fd in list_process_fds(pid) {
        if fd.proc_fdtype != libc::PROX_FDTYPE_SOCKET as u32 || fd.proc_fd < 0 {
            continue;
        }
        let mut s = SocketBuffer::zeroed();
        let n = unsafe {
            libc::proc_pidfdinfo(
                pid as i32,
                fd.proc_fd,
                PROC_PIDFDSOCKETINFO,
                s.bytes.as_mut_ptr().cast(),
                SOCKET_FDINFO_SIZE as i32,
            )
        };
        if n as usize != SOCKET_FDINFO_SIZE {
            continue;
        }
        let protocol_num = s.i32_at(OFF_PROTOCOL);
        let vflag = s.u8_at(OFF_IN_VFLAG);
        if vflag != 1 && vflag != 2 {
            continue;
        }
        let local_port = u16::from_be(s.i32_at(OFF_IN_LPORT) as u16);
        if local_port == 0 {
            continue;
        }
        let addr_bytes = &s.bytes[OFF_IN_LADDR..OFF_IN_LADDR + 16];
        let local_addr = if vflag == 1 {
            Ipv4Addr::new(
                addr_bytes[12],
                addr_bytes[13],
                addr_bytes[14],
                addr_bytes[15],
            )
            .to_string()
        } else {
            let mut a = [0u8; 16];
            a.copy_from_slice(addr_bytes);
            Ipv6Addr::from(a).to_string()
        };
        if protocol_num == 6 {
            let state = s.i32_at(OFF_TCP_STATE);
            if state == 1 {
                // TCPS_LISTEN
                out.push((
                    PortProtocol::Tcp,
                    local_addr,
                    local_port,
                    "LISTENING",
                    fd.proc_fd,
                ));
            }
        } else if protocol_num == 17 {
            // UDP sockets with a local bound port.
            out.push((
                PortProtocol::Udp,
                local_addr,
                local_port,
                "BOUND",
                fd.proc_fd,
            ));
        }
    }
    out
}

fn all_system_pids() -> Vec<u32> {
    unsafe {
        // SAFETY: proc_listpids with null buffer returns required byte count; second call fills buffer.
        let bytes = libc::proc_listpids(1, 0, std::ptr::null_mut(), 0);
        if bytes <= 0 {
            return Vec::new();
        }
        let mut buf = vec![0i32; (bytes as usize / std::mem::size_of::<i32>()) + 64];
        let got = libc::proc_listpids(
            1,
            0,
            buf.as_mut_ptr().cast(),
            (buf.len() * std::mem::size_of::<i32>()) as i32,
        );
        if got <= 0 {
            return Vec::new();
        }
        let count = (got as usize / std::mem::size_of::<i32>()).min(buf.len());
        buf.into_iter()
            .take(count)
            .filter(|&p| p > 0)
            .map(|p| p as u32)
            .collect()
    }
}

fn process_short_name(pid: u32) -> Option<String> {
    if pid == 0 || pid > i32::MAX as u32 {
        return None;
    }
    unsafe {
        // SAFETY: fixed-size C buffer filled by proc_pidinfo for PROC_PIDTBSDINFO.
        let mut bsd: libc::proc_bsdinfo = std::mem::zeroed();
        let got = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut bsd as *mut libc::proc_bsdinfo).cast(),
            std::mem::size_of::<libc::proc_bsdinfo>() as i32,
        );
        if got as usize != std::mem::size_of::<libc::proc_bsdinfo>() {
            return None;
        }
        let name = std::ffi::CStr::from_ptr(bsd.pbi_name.as_ptr())
            .to_string_lossy()
            .into_owned();
        if name.is_empty() { None } else { Some(name) }
    }
}

pub(crate) fn collect(
    _buffer: &mut Vec<u8>,
    processes: &[ProcessSample],
) -> Result<Vec<ListeningPort>, CoreError> {
    let names: HashMap<u32, String> = processes.iter().map(|p| (p.pid, p.name.clone())).collect();
    let mut pids: Vec<u32> = processes
        .iter()
        .map(|p| p.pid)
        .filter(|&p| p > 0 && p <= i32::MAX as u32)
        .collect();
    if pids.is_empty() {
        // Match Windows GetExtendedTcpTable semantics: an empty process list means
        // system-wide port enumeration rather than an empty result set.
        pids = all_system_pids();
    }
    let mut seen = BTreeSet::new();
    let mut ports = Vec::new();
    for pid in pids {
        for (protocol, local_addr, local_port, state, _) in socket_ports_for_pid(pid) {
            let key = (protocol, local_port, pid, local_addr.clone());
            if !seen.insert(key) {
                continue;
            }
            let process_name = names
                .get(&pid)
                .cloned()
                .or_else(|| process_short_name(pid))
                .unwrap_or_else(|| format!("PID {pid}"));
            ports.push(ListeningPort {
                protocol,
                local_addr,
                local_port,
                pid,
                process_name,
                state,
            });
        }
    }
    ports.sort_by(|a, b| {
        (a.local_port, a.protocol, a.pid, &a.local_addr).cmp(&(
            b.local_port,
            b.protocol,
            b.pid,
            &b.local_addr,
        ))
    });
    Ok(ports)
}

pub fn disconnect_tcp_port_connections(
    _local_addr: &str,
    _local_port: u16,
    _pid: u32,
) -> Result<usize, CoreError> {
    // XNU does not expose a SetTcpEntry-equivalent for closing another process's TCP TCB
    // from user space without a privileged kernel extension or Endpoint Security entitlement.
    Err(CoreError::AccessDenied)
}

#[cfg(test)]
mod tests {
    #[test]
    fn detects_our_own_loopback_listener_with_exact_port_and_address() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let expected_port = listener.local_addr().unwrap().port();
        let found = super::socket_ports_for_pid(std::process::id());
        assert!(
            found.iter().any(|(proto, addr, port, state, _)| {
                *proto == super::PortProtocol::Tcp
                    && addr == "127.0.0.1"
                    && *port == expected_port
                    && *state == "LISTENING"
            }),
            "expected listener on port {expected_port}, got {found:?}"
        );

        // Empty process slice must still find the system's listening sockets (O2).
        let via_collect = super::collect(&mut Vec::new(), &[]).unwrap();
        assert!(via_collect.iter().any(|p| {
            p.pid == std::process::id()
                && p.local_port == expected_port
                && p.local_addr == "127.0.0.1"
                && p.protocol == super::PortProtocol::Tcp
        }));
    }
}
