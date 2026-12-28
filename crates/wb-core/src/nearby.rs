// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Servers that announce themselves on the local network: one question of
//! DNS-SD (RFC 6763) over multicast DNS (RFC 6762), asked from a port of our
//! own, so that the answers come to us alone and the system's own responder
//! is not in the way. What is read is anybody's: every length is checked.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

const SERVICE: &str = "_nucleus._tcp.local";
const GROUP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 251), 5353);
const A: u16 = 1;
const PTR: u16 = 12;
const SRV: u16 = 33;
/// More than this are not listened to.
const MOST: usize = 64;

type Name = Vec<Vec<u8>>;

fn name(s: &str) -> Name {
    s.split('.').map(|l| l.as_bytes().to_vec()).collect()
}

fn question() -> Vec<u8> {
    // Its number, a plain question, one of them.
    let mut out = vec![0, 7, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for l in name(SERVICE) {
        out.push(l.len() as u8);
        out.extend(l);
    }
    out.extend([0, 0, PTR as u8, 0, 1]);
    out
}

struct Reader<'a> {
    all: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn u16(&mut self) -> Option<u16> {
        let b = self.all.get(self.at..self.at + 2)?;
        self.at += 2;
        Some(u16::from_be_bytes([b[0], b[1]]))
    }

    /// In small letters. A pointer goes only backwards, so this ends.
    fn name(&mut self) -> Option<Name> {
        let (mut out, mut at, mut after, mut before) = (Name::new(), self.at, None, self.at);
        loop {
            let n = usize::from(*self.all.get(at)?);
            match n {
                0 => {
                    self.at = after.unwrap_or(at + 1);
                    return Some(out);
                }
                1..=63 if out.len() < 32 => {
                    out.push(self.all.get(at + 1..at + 1 + n)?.to_ascii_lowercase());
                    at += n + 1;
                }
                0xC0.. => {
                    let to = (n & 0x3F) << 8 | usize::from(*self.all.get(at + 1)?);
                    if to >= before {
                        return None;
                    }
                    after.get_or_insert(at + 2);
                    (at, before) = (to, to);
                }
                _ => return None,
            }
        }
    }
}

/// What was told so far, by whoever told it.
#[derive(Default)]
struct Heard {
    services: Vec<Name>,
    at: HashMap<Name, (u16, Name)>,
    hosts: HashMap<Name, Ipv4Addr>,
}

impl Heard {
    /// None: the message is cut short; what came before that is kept.
    fn read(&mut self, message: &[u8]) -> Option<()> {
        let mut r = Reader { all: message, at: 2 };
        // An answer, not a question.
        if r.u16()? & 0x8000 == 0 {
            return None;
        }
        let questions = r.u16()?;
        let records = [r.u16()?, r.u16()?, r.u16()?].into_iter().map(usize::from).sum::<usize>();
        for _ in 0..questions {
            r.name()?;
            r.at += 4;
        }
        for _ in 0..records.min(4 * MOST) {
            let (owner, kind) = (r.name()?, r.u16()?);
            // Its class and how long it holds.
            r.at += 6;
            let len = usize::from(r.u16()?);
            let end = r.at + len;
            let data = message.get(r.at..end)?;
            match kind {
                PTR if owner == name(SERVICE) && self.services.len() < MOST => {
                    let one = r.name()?;
                    if !self.services.contains(&one) {
                        self.services.push(one);
                    }
                }
                SRV if self.at.len() < MOST => {
                    r.at += 4;
                    let port = r.u16()?;
                    self.at.insert(owner, (port, r.name()?));
                }
                A if self.hosts.len() < MOST => {
                    if let [a, b, c, d] = *data {
                        self.hosts.insert(owner, Ipv4Addr::new(a, b, c, d));
                    }
                }
                _ => {}
            }
            r.at = end;
        }
        Some(())
    }

    fn servers(&self) -> Vec<SocketAddrV4> {
        let one = |s: &Name| {
            let (port, host) = self.at.get(s)?;
            let ip = *self.hosts.get(host)?;
            (near(ip) && *port > 0).then(|| SocketAddrV4::new(ip, *port))
        };
        self.services.iter().filter_map(one).collect()
    }
}

/// Whether an address may be on this network: nobody can have us knock at a
/// public one.
fn near(a: Ipv4Addr) -> bool {
    let [x, y, ..] = a.octets();
    a.is_private() || a.is_link_local() || a.is_loopback() || x == 100 && (64..128).contains(&y)
}

/// Whether the address is this machine's. Nothing is sent: a socket's own
/// address is the route's.
pub(crate) fn own(a: Ipv4Addr) -> bool {
    let from = || {
        let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        s.connect((a, 9)).ok()?;
        s.local_addr().ok()
    };
    from().is_some_and(|f| f.ip() == a)
}

/// Asks twice, as a message may be lost; no network, no servers.
pub(crate) fn listen(wait: Duration) -> Vec<SocketAddrV4> {
    ask(GROUP, wait).unwrap_or_default()
}

fn ask(group: SocketAddrV4, wait: Duration) -> std::io::Result<Vec<SocketAddrV4>> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    s.set_read_timeout(Some(Duration::from_millis(100)))?;
    let (since, mut asked, mut heard) = (Instant::now(), 0, Heard::default());
    let mut buf = [0; 9000];
    while since.elapsed() < wait {
        if asked < 2 && since.elapsed() >= asked * wait / 3 {
            s.send_to(&question(), group)?;
            asked += 1;
        }
        if let Ok((n, _)) = s.recv_from(&mut buf) {
            let _ = heard.read(&buf[..n]);
        }
    }
    Ok(heard.servers())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(owner: &[u8], kind: u16, data: &[u8]) -> Vec<u8> {
        let mut out = owner.to_vec();
        out.extend(kind.to_be_bytes());
        out.extend([0, 1, 0, 0, 0, 10]);
        out.extend((data.len() as u16).to_be_bytes());
        out.extend(data);
        out
    }

    /// The question sent back, then where one server is; its service's name
    /// begins at 12, `local` at 26.
    fn an_answer(ip: [u8; 4]) -> Vec<u8> {
        let mut out = question();
        (out[2], out[7], out[11]) = (0x84, 1, 2);
        let one = [b"\x01n".as_slice(), &[0xC0, 12]].concat();
        let host = [b"\x01h".as_slice(), &[0xC0, 26]].concat();
        out.extend(record(&[0xC0, 12], PTR, &one));
        out.extend(record(&one, SRV, &[&[0, 0, 0, 0, 0x4E, 0x43], &host[..]].concat()));
        out.extend(record(&host, A, &ip));
        out
    }

    #[test]
    fn a_server_heard() {
        let mut h = Heard::default();
        h.read(&an_answer([192, 168, 1, 7])).unwrap();
        assert_eq!(h.servers(), ["192.168.1.7:20035".parse().unwrap()]);
        // Nobody sends us to an address outside.
        let mut h = Heard::default();
        h.read(&an_answer([8, 8, 8, 8])).unwrap();
        assert!(h.servers().is_empty());
        // Nor is a question an answer.
        assert!(Heard::default().read(&question()).is_none());
    }

    #[test]
    fn anybodys_bytes() {
        let whole = an_answer([10, 0, 0, 1]);
        for n in 0..whole.len() {
            let _ = Heard::default().read(&whole[..n]);
        }
        let (mut x, mut bytes) = (0x9E37_79B9_7F4A_7C15_u64, whole);
        for _ in 0..100_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let at = (x >> 16) as usize % bytes.len();
            bytes[at] = x as u8;
            let _ = Heard::default().read(&bytes);
        }
    }

    #[test]
    fn asked_and_answered() {
        let there = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = there.local_addr().unwrap().to_string().parse().unwrap();
        let t = std::thread::spawn(move || {
            let mut buf = [0; 512];
            let (n, from) = there.recv_from(&mut buf).unwrap();
            assert_eq!(buf[..n], question());
            there.send_to(&an_answer([10, 1, 2, 3]), from).unwrap();
        });
        let got = ask(at, Duration::from_millis(600)).unwrap();
        t.join().unwrap();
        assert_eq!(got, ["10.1.2.3:20035".parse().unwrap()]);
        assert!(own(Ipv4Addr::LOCALHOST));
    }
}
