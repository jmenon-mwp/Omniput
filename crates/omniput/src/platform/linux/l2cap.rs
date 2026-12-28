//! Bluetooth Classic HID over L2CAP: a control and an
//! interrupt channel to each paired computer. Implements the core's
//! `HidTransport`.
//!
//! Every socket asks for security level medium: paired and encrypted only.
//! Connections from addresses that aren't paired are closed at once, except
//! while pairing. Calling a computer doesn't stop the program: connects run
//! in the background and report back.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

use omniput_core::event::Event;
use omniput_core::platform::HidTransport;
use omniput_core::report::Report;

use super::hidp::{self, Control, PSM_CONTROL, PSM_INTERRUPT};
use super::now;

/// How long a call to a computer may take, per channel.
const CONNECT_TIMEOUT_MS: u64 = 6000;

const AF_BLUETOOTH: libc::c_int = 31;
const BTPROTO_L2CAP: libc::c_int = 0;
const SOL_BLUETOOTH: libc::c_int = 274;
const BT_SECURITY: libc::c_int = 4;
const BT_SECURITY_MEDIUM: u8 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SockaddrL2 {
    family: libc::sa_family_t,
    psm: u16, // little endian
    bdaddr: [u8; 6],
    cid: u16,
    bdaddr_type: u8,
}

#[derive(Debug)]
pub struct LinkError(pub String);
impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for LinkError {}

/// "AA:BB:CC:DD:EE:FF" to the kernel's byte order (reversed).
pub fn parse_address(text: &str) -> Option<[u8; 6]> {
    let parts: Vec<u8> = text
        .split(':')
        .map(|p| u8::from_str_radix(p, 16))
        .collect::<Result<_, _>>()
        .ok()?;
    let mut out: [u8; 6] = parts.try_into().ok()?;
    out.reverse();
    Some(out)
}

pub fn format_address(bdaddr: &[u8; 6]) -> String {
    bdaddr
        .iter()
        .rev()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn socket(nonblocking: bool) -> io::Result<OwnedFd> {
    let mut kind = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC;
    if nonblocking {
        kind |= libc::SOCK_NONBLOCK;
    }
    let fd = unsafe { libc::socket(AF_BLUETOOTH, kind, BTPROTO_L2CAP) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let security = [BT_SECURITY_MEDIUM, 0u8];
    check(unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            SOL_BLUETOOTH,
            BT_SECURITY,
            security.as_ptr().cast(),
            2,
        )
    })?;
    Ok(fd)
}

fn check(r: libc::c_int) -> io::Result<()> {
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn addr(bdaddr: [u8; 6], psm: u16) -> SockaddrL2 {
    SockaddrL2 {
        family: AF_BLUETOOTH as libc::sa_family_t,
        psm: psm.to_le(),
        bdaddr,
        ..Default::default()
    }
}

fn bind(fd: &OwnedFd, adapter: [u8; 6], psm: u16) -> io::Result<()> {
    let a = addr(adapter, psm);
    check(unsafe {
        libc::bind(
            fd.as_raw_fd(),
            (&a as *const SockaddrL2).cast(),
            size_of::<SockaddrL2>() as u32,
        )
    })
}

/// Blocking from now on, with sends giving up after a second, so a stuck
/// link can't freeze input for long.
fn settle(fd: &OwnedFd) -> io::Result<()> {
    let raw = fd.as_raw_fd();
    unsafe {
        let flags = libc::fcntl(raw, libc::F_GETFL);
        check(libc::fcntl(raw, libc::F_SETFL, flags & !libc::O_NONBLOCK))?;
        let tv = libc::timeval {
            tv_sec: 1,
            tv_usec: 0,
        };
        check(libc::setsockopt(
            raw,
            libc::SOL_SOCKET,
            libc::SO_SNDTIMEO,
            (&tv as *const libc::timeval).cast(),
            size_of::<libc::timeval>() as u32,
        ))
    }
}

/// A call in progress: the control channel first, then the interrupt one.
struct Dialing {
    fd: OwnedFd,
    control: Option<OwnedFd>,
    deadline: u64,
}

/// What `poll` asks the main loop to watch for.
pub enum Watch {
    Listener(usize),
    Half(String),
    Control(String),
    Interrupt(String),
    Dialing(String),
}

pub struct L2cap {
    adapter: [u8; 6],
    listeners: [OwnedFd; 2],
    /// Paired computers' addresses, in slot order.
    addresses: Vec<String>,
    conns: HashMap<String, (OwnedFd, OwnedFd)>,
    half: HashMap<String, OwnedFd>,
    dialing: HashMap<String, Dialing>,
    pub pairing: bool,
    /// Events for the core, and newly paired addresses, for the main loop.
    pub events: Vec<Event>,
    pub new_computers: Vec<String>,
}

impl L2cap {
    pub fn open(adapter: &str, addresses: Vec<String>, pairing: bool) -> io::Result<L2cap> {
        let adapter = parse_address(adapter)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad adapter address"))?;
        let listener = |psm| -> io::Result<OwnedFd> {
            let fd = socket(true)?;
            bind(&fd, adapter, psm)?;
            check(unsafe { libc::listen(fd.as_raw_fd(), 4) })?;
            Ok(fd)
        };
        Ok(L2cap {
            adapter,
            listeners: [listener(PSM_CONTROL)?, listener(PSM_INTERRUPT)?],
            addresses,
            conns: HashMap::new(),
            half: HashMap::new(),
            dialing: HashMap::new(),
            pairing,
            events: Vec::new(),
            new_computers: Vec::new(),
        })
    }

    pub fn set_addresses(&mut self, addresses: Vec<String>) {
        self.addresses = addresses;
        let keep = &self.addresses;
        self.conns.retain(|a, _| keep.contains(a));
    }

    pub fn slot(&self, address: &str) -> Option<u8> {
        self.addresses
            .iter()
            .position(|a| a == address)
            .map(|i| i as u8 + 1)
    }

    pub fn is_connected(&self, address: &str) -> bool {
        self.conns.contains_key(address)
    }

    /// File descriptors to poll, and for what.
    pub fn watches(&self) -> Vec<(RawFd, i16, Watch)> {
        let mut out = vec![
            (
                self.listeners[0].as_raw_fd(),
                libc::POLLIN,
                Watch::Listener(0),
            ),
            (
                self.listeners[1].as_raw_fd(),
                libc::POLLIN,
                Watch::Listener(1),
            ),
        ];
        for (a, fd) in &self.half {
            out.push((fd.as_raw_fd(), libc::POLLIN, Watch::Half(a.clone())));
        }
        for (a, (c, i)) in &self.conns {
            out.push((c.as_raw_fd(), libc::POLLIN, Watch::Control(a.clone())));
            out.push((i.as_raw_fd(), libc::POLLIN, Watch::Interrupt(a.clone())));
        }
        for (a, d) in &self.dialing {
            out.push((d.fd.as_raw_fd(), libc::POLLOUT, Watch::Dialing(a.clone())));
        }
        out
    }

    pub fn next_deadline(&self) -> Option<u64> {
        self.dialing.values().map(|d| d.deadline).min()
    }

    /// Calls that took too long.
    pub fn expire(&mut self, t: u64) {
        let late: Vec<String> = self
            .dialing
            .iter()
            .filter(|(_, d)| d.deadline <= t)
            .map(|(a, _)| a.clone())
            .collect();
        for a in late {
            self.dialing.remove(&a);
            if let Some(slot) = self.slot(&a) {
                self.events.push(Event::ConnectFailed { slot });
            }
        }
    }

    pub fn ready(&mut self, watch: Watch, revents: i16) {
        match watch {
            Watch::Listener(i) => self.accept(i),
            Watch::Half(a) => {
                // A half-open control channel closed before its partner came.
                if revents & (libc::POLLHUP | libc::POLLERR) != 0 {
                    self.half.remove(&a);
                }
            }
            Watch::Control(a) => self.control(&a),
            Watch::Interrupt(a) => {
                // Gone already if its control channel closed in the same poll.
                let Some((_, interrupt)) = self.conns.get(&a) else {
                    return;
                };
                let mut buf = [0u8; 64];
                let fd = interrupt.as_raw_fd();
                let n = unsafe {
                    libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT)
                };
                if n == 0 || (n < 0 && !would_block()) {
                    self.lost(&a);
                }
            }
            Watch::Dialing(a) => self.dialed(&a),
        }
    }

    fn accept(&mut self, which: usize) {
        let mut peer = SockaddrL2::default();
        let mut len = size_of::<SockaddrL2>() as u32;
        let fd = unsafe {
            libc::accept4(
                self.listeners[which].as_raw_fd(),
                (&mut peer as *mut SockaddrL2).cast(),
                &mut len,
                libc::SOCK_CLOEXEC,
            )
        };
        if fd < 0 {
            return;
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let address = format_address(&peer.bdaddr);
        let welcome = self.addresses.contains(&address)
            || (self.pairing && self.addresses.len() < omniput_core::MAX_TARGETS as usize);
        if !welcome {
            return; // not a computer we paired with: dropping fd closes it
        }
        if which == 0 {
            self.half.insert(address, fd);
        } else if let Some(control) = self.half.remove(&address) {
            self.opened(address, control, fd);
        }
    }

    fn opened(&mut self, address: String, control: OwnedFd, interrupt: OwnedFd) {
        if settle(&control).is_err() || settle(&interrupt).is_err() {
            return;
        }
        self.dialing.remove(&address);
        self.conns.insert(address.clone(), (control, interrupt));
        match self.slot(&address) {
            Some(slot) => self.events.push(Event::LinkUp { slot }),
            None => {
                self.pairing = false;
                self.new_computers.push(address);
            }
        }
    }

    fn control(&mut self, address: &str) {
        let Some((control, _)) = self.conns.get(address) else {
            return;
        };
        let fd = control.as_raw_fd();
        let mut buf = [0u8; 1024];
        let n = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) };
        if n < 0 && would_block() {
            return;
        }
        if n <= 0 {
            self.lost(address);
            return;
        }
        match hidp::control(&buf[..n as usize]) {
            Control::Reply(reply) => {
                let sent = unsafe {
                    libc::send(fd, reply.as_ptr().cast(), reply.len(), libc::MSG_NOSIGNAL)
                };
                if sent < 0 {
                    self.lost(address);
                }
            }
            Control::Ignore => {}
            Control::Unplugged => self.lost(address),
        }
    }

    fn lost(&mut self, address: &str) {
        self.conns.remove(address);
        if let Some(slot) = self.slot(address) {
            self.events.push(Event::LinkDown { slot });
        }
    }

    fn dial(&self, address: &str, psm: u16) -> io::Result<OwnedFd> {
        let peer = parse_address(address)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad address"))?;
        let fd = socket(true)?;
        bind(&fd, self.adapter, 0)?;
        let a = addr(peer, psm);
        let r = unsafe {
            libc::connect(
                fd.as_raw_fd(),
                (&a as *const SockaddrL2).cast(),
                size_of::<SockaddrL2>() as u32,
            )
        };
        if r < 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::EINPROGRESS) {
                return Err(e);
            }
        }
        Ok(fd)
    }

    fn dialed(&mut self, address: &str) {
        let Some(mut d) = self.dialing.remove(address) else {
            return;
        };
        let mut err: libc::c_int = 0;
        let mut len = size_of::<libc::c_int>() as u32;
        unsafe {
            libc::getsockopt(
                d.fd.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_ERROR,
                (&mut err as *mut libc::c_int).cast(),
                &mut len,
            );
        }
        let failed = |me: &mut L2cap| {
            if let Some(slot) = me.slot(address) {
                me.events.push(Event::ConnectFailed { slot });
            }
        };
        if err != 0 {
            return failed(self);
        }
        match d.control.take() {
            None => match self.dial(address, PSM_INTERRUPT) {
                Ok(fd) => {
                    let control = std::mem::replace(&mut d.fd, fd);
                    d.control = Some(control);
                    d.deadline = now() + CONNECT_TIMEOUT_MS;
                    self.dialing.insert(address.to_string(), d);
                }
                Err(_) => failed(self),
            },
            Some(control) => self.opened(address.to_string(), control, d.fd),
        }
    }

    /// Call every paired computer that isn't connected.
    pub fn connect_all(&mut self) {
        for slot in 1..=self.addresses.len() as u8 {
            let _ = self.connect(slot);
        }
    }

    pub fn close_all(&mut self) {
        self.conns.clear();
        self.half.clear();
        self.dialing.clear();
    }
}

fn would_block() -> bool {
    let e = io::Error::last_os_error().raw_os_error();
    e == Some(libc::EAGAIN) || e == Some(libc::EWOULDBLOCK)
}

impl HidTransport for L2cap {
    type Error = LinkError;

    fn connect(&mut self, slot: u8) -> Result<(), LinkError> {
        let address = self
            .addresses
            .get((slot as usize).wrapping_sub(1))
            .cloned()
            .ok_or_else(|| LinkError(format!("no computer on slot {slot}")))?;
        if self.conns.contains_key(&address) {
            self.events.push(Event::LinkUp { slot });
            return Ok(());
        }
        if self.dialing.contains_key(&address) {
            return Ok(());
        }
        let fd = self
            .dial(&address, PSM_CONTROL)
            .map_err(|e| LinkError(e.to_string()))?;
        self.dialing.insert(
            address,
            Dialing {
                fd,
                control: None,
                deadline: now() + CONNECT_TIMEOUT_MS,
            },
        );
        Ok(())
    }

    fn send(&mut self, slot: u8, report: &Report) -> Result<(), LinkError> {
        let address = self
            .addresses
            .get((slot as usize).wrapping_sub(1))
            .ok_or_else(|| LinkError(format!("no computer on slot {slot}")))?;
        let (_, interrupt) = self
            .conns
            .get(address)
            .ok_or_else(|| LinkError("not connected".into()))?;
        let data = hidp::frame(report);
        let n = unsafe {
            libc::send(
                interrupt.as_raw_fd(),
                data.as_ptr().cast(),
                data.len(),
                libc::MSG_NOSIGNAL,
            )
        };
        if n < 0 {
            let e = io::Error::last_os_error();
            let address = address.clone();
            self.conns.remove(&address);
            return Err(LinkError(e.to_string()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_round_trip_in_kernel_order() {
        let a = parse_address("00:11:22:33:44:55").unwrap();
        assert_eq!(a, [0x55, 0x44, 0x33, 0x22, 0x11, 0x00]);
        assert_eq!(format_address(&a), "00:11:22:33:44:55");
        assert_eq!(parse_address("nope"), None);
        assert_eq!(parse_address("00:11:22:33:44"), None);
    }

    #[test]
    fn sockaddr_has_the_kernel_layout() {
        assert_eq!(size_of::<SockaddrL2>(), 14);
    }
}
