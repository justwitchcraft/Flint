//! The line between a device and a server. Both prove that they know the key without sending it,
//! and everything after that is encrypted. This is the Noise protocol, pattern `NNpsk0`.

use super::key::Key;
use super::shelf::{Entry, Sum, Unclear};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use snow::{Builder, TransportState};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, Shutdown, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// The port that is used unless another one is given. It spells NOTE on the keys of a phone.
pub const PORT: u16 = 6683;
/// How long a side may be silent when it should say something.
pub const PATIENCE: Duration = Duration::from_secs(30);
/// A server answers at least this often, even if nothing changed.
pub const PULSE: Duration = Duration::from_secs(40);
/// How long it may take until both sides know each other.
const GREETING: Duration = Duration::from_secs(10);

const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
/// Both sides begin with this, so that anything else that answers is recognized at once. The last
/// byte is the version of what is said on the line.
const MAGIC: &[u8; 6] = b"FLINT\x01";
/// What a message of the greeting takes.
const STEP: usize = 48;
/// The largest piece that is encrypted at once, and what that adds.
const PIECE: usize = 65535 - TAG;
const TAG: usize = 16;
/// The largest list. One of 100,000 files takes a tenth of this.
const LONGEST: usize = 200 << 20;

/// What a device says. Paths have `/` between their parts everywhere.
#[derive(Debug, Serialize, Deserialize)]
pub enum Ask {
    /// Comes first.
    Hello {
        device: String,
    },
    /// What changed since a certain point, or everything there is since 0.
    Changes {
        since: u64,
    },
    /// This is answered once something changed, or when it is time for a sign of life.
    Wait {
        since: u64,
    },
    Take {
        files: Vec<(String, Sum)>,
    },
    /// The contents of all of them follow.
    Give {
        files: Vec<Gift>,
    },
    Remove {
        files: Vec<(String, Sum)>,
    },
    Move {
        files: Vec<(String, String, Sum)>,
    },
}

/// A file for the server.
#[derive(Debug, Serialize, Deserialize)]
pub struct Gift {
    pub path: String,
    /// What the device believes to be there now. Something else is never replaced.
    pub was: Option<Sum>,
    pub now: Entry,
}

/// What a server says.
#[derive(Debug, Serialize, Deserialize)]
pub enum Answer {
    /// `run` is different every time the server starts, and then its counting starts again too.
    Hello {
        run: u64,
        folder: String,
    },
    /// `unclear` is always complete. Files in it are there, whatever else is said about them.
    Changes {
        seq: u64,
        files: Vec<(String, Option<Entry>)>,
        unclear: Unclear,
    },
    Now {
        seq: u64,
    },
    /// The contents follow, except for files that are different by now.
    Files {
        sizes: Vec<Option<u64>>,
    },
    Done {
        results: Vec<Result<(), Refusal>>,
    },
    /// Nothing can be done at the moment.
    Sorry {
        why: String,
    },
}

/// Why a file was left as it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    /// It is not what the other side believed.
    Changed,
    Failed(String),
}

impl From<io::Error> for Refusal {
    fn from(e: io::Error) -> Self {
        Self::Failed(e.to_string())
    }
}

/// Ends a line from another thread.
pub type End = Box<dyn Fn() + Send + Sync>;

pub struct Line {
    stream: TcpStream,
    noise: TransportState,
    /// What arrived, and how much of it was read.
    got: Vec<u8>,
    at: usize,
    /// What still has to be sent.
    out: Vec<u8>,
    /// Encrypted pieces, with their length in front.
    sealed: Vec<u8>,
}

fn broken(why: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, why)
}

/// Splits `host`, `host:port`, `[::1]:port` and what `flint://` is in front of.
pub fn address(text: &str) -> Result<(String, u16), String> {
    let text = text.trim().trim_start_matches("flint://").trim_end_matches('/');
    let wrong = || format!("{text} is not an address");
    let port = |p: &str| p.parse().ok().filter(|p| *p > 0).ok_or_else(wrong);
    let (host, port) = match text.strip_prefix('[').and_then(|t| t.split_once(']')) {
        Some((host, "")) => (host, PORT),
        Some((host, rest)) => (host, port(rest.strip_prefix(':').ok_or_else(wrong)?)?),
        None if text.parse::<IpAddr>().is_ok() => (text, PORT),
        None => match text.split_once(':') {
            Some((host, p)) => (host, port(p)?),
            None => (text, PORT),
        },
    };
    let odd = |c: char| c.is_whitespace() || c.is_control() || "/@?#".contains(c);
    if host.is_empty() || host.contains(odd) {
        return Err(if text.is_empty() { "The address is missing".into() } else { wrong() });
    }
    Ok((host.to_owned(), port))
}

/// Tries every address that a name stands for.
fn reach(host: &str, port: u16) -> io::Result<TcpStream> {
    let nobody = || io::Error::new(ErrorKind::NotFound, format!("{host} cannot be found"));
    let mut last = nobody();
    for to in (host, port).to_socket_addrs().map_err(|_| nobody())? {
        match TcpStream::connect_timeout(&to, Duration::from_secs(5)) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = e,
        }
    }
    let why = match last.kind() {
        ErrorKind::ConnectionRefused => format!("No server answers at {host}, port {port}"),
        ErrorKind::TimedOut | ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable => {
            format!("{host} cannot be reached")
        }
        _ => return Err(last),
    };
    Err(io::Error::new(last.kind(), why))
}

/// Says in words what happened to a line.
fn plain(e: io::Error) -> io::Error {
    let why = match e.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => "The other side does not answer",
        ErrorKind::ConnectionReset
        | ErrorKind::ConnectionAborted
        | ErrorKind::BrokenPipe
        | ErrorKind::UnexpectedEof => "The connection was lost",
        _ => return e,
    };
    io::Error::new(e.kind(), why)
}

/// Reads within the time that is left, so nobody can hold a line by saying a little now and then.
fn read_until(stream: &mut TcpStream, buf: &mut [u8], end: Instant) -> io::Result<()> {
    let mut at = 0;
    while at < buf.len() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(plain(ErrorKind::TimedOut.into()));
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut buf[at..]) {
            Ok(0) => return Err(plain(ErrorKind::UnexpectedEof.into())),
            Ok(n) => at += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(plain(e)),
        }
    }
    Ok(())
}

impl Line {
    /// Calls a server.
    pub fn open(host: &str, port: u16, key: &Key) -> io::Result<Self> {
        let mut stream = reach(host, port)?;
        let end = Instant::now() + GREETING;
        stream.set_write_timeout(Some(PATIENCE))?;
        stream.set_nodelay(true)?;
        let secret = key.secret();
        let mut noise = pattern()?.psk(0, &secret).map_err(io::Error::other)?;
        noise = noise.prologue(MAGIC).map_err(io::Error::other)?;
        let mut noise = noise.build_initiator().map_err(io::Error::other)?;
        let mut hello = MAGIC.to_vec();
        hello.resize(MAGIC.len() + STEP, 0);
        noise.write_message(&[], &mut hello[MAGIC.len()..]).map_err(io::Error::other)?;
        stream.write_all(&hello).map_err(plain)?;

        let mut reply = [0; MAGIC.len() + 1];
        let stranger = || broken(&format!("What answers at {host}, port {port} is not Flint"));
        read_until(&mut stream, &mut reply, end).map_err(|e| match e.kind() {
            ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset => stranger(),
            _ => e,
        })?;
        if reply[..5] != MAGIC[..5] {
            return Err(stranger());
        }
        match reply[MAGIC.len()..] {
            _ if reply[5] != MAGIC[5] => {
                return Err(broken("The server has another version of Flint. Update both"));
            }
            [1] => {}
            _ => {
                let why = "The server does not accept this key";
                return Err(io::Error::new(ErrorKind::PermissionDenied, why));
            }
        }
        let mut step = [0; STEP];
        read_until(&mut stream, &mut step, end)?;
        noise.read_message(&step, &mut []).map_err(|_| broken("The server has another key"))?;
        Self::ready(stream, noise.into_transport_mode().map_err(io::Error::other)?)
    }

    /// Answers a device. Whoever does not know the key learns nothing but that.
    pub fn accept(mut stream: TcpStream, key: &Key) -> io::Result<Self> {
        let end = Instant::now() + GREETING;
        stream.set_write_timeout(Some(PATIENCE))?;
        stream.set_nodelay(true)?;
        let mut hello = [0; MAGIC.len() + STEP];
        read_until(&mut stream, &mut hello[..MAGIC.len()], end)?;
        if hello[..5] != MAGIC[..5] {
            return Err(broken("Not a device"));
        }
        let mut reply = MAGIC.to_vec();
        if hello[5] != MAGIC[5] {
            reply.push(0);
            stream.write_all(&reply)?;
            return Err(broken("Another version of Flint"));
        }
        read_until(&mut stream, &mut hello[MAGIC.len()..], end)?;
        let secret = key.secret();
        let mut noise = pattern()?.psk(0, &secret).map_err(io::Error::other)?;
        noise = noise.prologue(MAGIC).map_err(io::Error::other)?;
        let mut noise = noise.build_responder().map_err(io::Error::other)?;
        if noise.read_message(&hello[MAGIC.len()..], &mut []).is_err() {
            reply.push(0);
            stream.write_all(&reply)?;
            return Err(io::Error::new(ErrorKind::PermissionDenied, "Another key"));
        }
        reply.push(1);
        let start = reply.len();
        reply.resize(start + STEP, 0);
        noise.write_message(&[], &mut reply[start..]).map_err(io::Error::other)?;
        stream.write_all(&reply)?;
        Self::ready(stream, noise.into_transport_mode().map_err(io::Error::other)?)
    }

    fn ready(stream: TcpStream, noise: TransportState) -> io::Result<Self> {
        stream.set_read_timeout(Some(PATIENCE))?;
        let (got, out, sealed) = (Vec::new(), Vec::new(), Vec::new());
        Ok(Self { stream, noise, got, at: 0, out, sealed })
    }

    /// How long the other side may be silent from now on.
    pub fn patience(&self, time: Duration) -> io::Result<()> {
        self.stream.set_read_timeout(Some(time))
    }

    pub fn end(&self) -> io::Result<End> {
        let stream = self.stream.try_clone()?;
        Ok(Box::new(move || _ = stream.shutdown(Shutdown::Both)))
    }

    /// Says something, and sends it unless contents follow.
    pub fn say(&mut self, what: &impl Serialize) -> io::Result<()> {
        let text = serde_json::to_vec(what)?;
        self.write_all(&(text.len() as u64).to_be_bytes())?;
        self.write_all(&text)
    }

    pub fn hear<T: DeserializeOwned>(&mut self) -> io::Result<T> {
        let mut long = [0; 8];
        self.read_exact(&mut long)?;
        let long = u64::from_be_bytes(long);
        if long > LONGEST as u64 {
            return Err(broken("This list is too long"));
        }
        // Takes no more memory than what really arrives.
        let mut text = Vec::new();
        if Read::by_ref(self).take(long).read_to_end(&mut text)? as u64 != long {
            return Err(plain(ErrorKind::UnexpectedEof.into()));
        }
        Ok(serde_json::from_slice(&text)?)
    }

    fn seal(&mut self) -> io::Result<()> {
        self.sealed.resize(2 + self.out.len() + TAG, 0);
        let long = self.noise.write_message(&self.out, &mut self.sealed[2..]);
        let long = long.map_err(io::Error::other)?;
        self.sealed[..2].copy_from_slice(&(long as u16).to_be_bytes());
        self.out.clear();
        self.stream.write_all(&self.sealed[..2 + long]).map_err(plain)
    }
}

fn pattern() -> io::Result<Builder<'static>> {
    Ok(Builder::new(PATTERN.parse().map_err(io::Error::other)?))
}

impl Read for Line {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.at == self.got.len() {
            let mut long = [0; 2];
            self.stream.read_exact(&mut long).map_err(plain)?;
            self.sealed.resize(usize::from(u16::from_be_bytes(long)), 0);
            self.stream.read_exact(&mut self.sealed).map_err(plain)?;
            self.got.resize(self.sealed.len(), 0);
            let read = self.noise.read_message(&self.sealed, &mut self.got);
            let read = read.map_err(|_| broken("The line was tampered with"))?;
            self.got.truncate(read);
            self.at = 0;
        }
        let n = buf.len().min(self.got.len() - self.at);
        buf[..n].copy_from_slice(&self.got[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

impl Write for Line {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = buf.len().min(PIECE - self.out.len());
        self.out.extend_from_slice(&buf[..n]);
        if self.out.len() == PIECE {
            self.seal()?;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.out.is_empty() {
            self.seal()?;
        }
        self.stream.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    /// Something that listens, and its port.
    fn listener() -> (TcpListener, u16) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        (l, port)
    }

    /// Passes on what both sides say after `change` had a look at it. Returns its port.
    fn between(to: u16, change: fn(&mut [u8], usize)) -> (u16, thread::JoinHandle<Vec<u8>>) {
        let (l, port) = listener();
        let work = move || {
            let (a, _) = l.accept().unwrap();
            let b = TcpStream::connect(("127.0.0.1", to)).unwrap();
            let pass = move |mut from: TcpStream, mut to: TcpStream| {
                let (mut all, mut buf) = (Vec::new(), [0; 4096]);
                while let Ok(n @ 1..) = from.read(&mut buf) {
                    change(&mut buf[..n], all.len());
                    all.extend_from_slice(&buf[..n]);
                    if to.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
                _ = to.shutdown(Shutdown::Write);
                all
            };
            let (a2, b2) = (a.try_clone().unwrap(), b.try_clone().unwrap());
            let back = thread::spawn(move || pass(b2, a2));
            let mut all = pass(a, b);
            all.extend(back.join().unwrap());
            all
        };
        (port, thread::spawn(work))
    }

    /// Answers one device with what it says, the contents in capitals.
    fn echo(key: &Key) -> (u16, thread::JoinHandle<io::Result<()>>) {
        let (l, port) = listener();
        let key = key.clone();
        let work = move || {
            let mut line = Line::accept(l.accept()?.0, &key)?;
            let long: usize = line.hear()?;
            let mut text = vec![0; long];
            line.read_exact(&mut text)?;
            line.say(&text.len())?;
            line.write_all(&text.to_ascii_uppercase())?;
            line.flush()
        };
        (port, thread::spawn(work))
    }

    fn talk(port: u16, key: &Key, text: &[u8]) -> io::Result<Vec<u8>> {
        let mut line = Line::open("127.0.0.1", port, key)?;
        line.say(&text.len())?;
        line.write_all(text)?;
        line.flush()?;
        let mut back = vec![0; line.hear()?];
        line.read_exact(&mut back)?;
        Ok(back)
    }

    #[test]
    fn what_is_said_arrives_and_nobody_else_can_read_it() {
        let key = Key::random().unwrap();
        for long in [0, 1, PIECE - 1, PIECE, 3 * PIECE + 5] {
            let text: Vec<u8> = b"my secret garden ".iter().copied().cycle().take(long).collect();
            let (port, server) = echo(&key);
            let (port, seen) = between(port, |_, _| {});
            assert_eq!(talk(port, &key, &text).unwrap(), text.to_ascii_uppercase());
            server.join().unwrap().unwrap();
            let seen = seen.join().unwrap();
            assert!(seen.len() > 2 * long);
            let shows = |what: &[u8]| seen.windows(what.len()).any(|w| w == what);
            assert!(!shows(b"secret") && !shows(b"SECRET") && !shows(&key.secret()[..8]));
        }
    }

    #[test]
    fn strangers_are_turned_away() {
        let (key, other) = (Key::random().unwrap(), Key::random().unwrap());
        let (port, server) = echo(&key);
        let e = talk(port, &other, b"hello").unwrap_err();
        assert_eq!(e.to_string(), "The server does not accept this key");
        assert_eq!(server.join().unwrap().unwrap_err().kind(), ErrorKind::PermissionDenied);

        // Repeating what a device said earlier does not help without the key.
        let (port, server) = echo(&key);
        let (port, seen) = between(port, |_, _| {});
        talk(port, &key, b"hello").unwrap();
        server.join().unwrap().unwrap();
        let seen = seen.join().unwrap();
        let (port, server) = echo(&key);
        let mut again = TcpStream::connect(("127.0.0.1", port)).unwrap();
        again.write_all(&seen).unwrap();
        assert_eq!(server.join().unwrap().unwrap_err().to_string(), "The line was tampered with");

        // Another program, and a server that is newer.
        for (says, why) in [
            (&b"HTTP/1.1 400 Bad Request\r\n"[..], "is not Flint"),
            (b"", "is not Flint"),
            (b"FLINT\x02\x00", "another version"),
        ] {
            let (l, port) = listener();
            let server = thread::spawn(move || {
                let (mut s, _) = l.accept().unwrap();
                s.read_exact(&mut [0; 54]).unwrap();
                s.write_all(says).unwrap();
            });
            let e = talk(port, &key, b"").unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
            server.join().unwrap();
        }
        let (l, port) = listener();
        drop(l);
        let e = talk(port, &key, b"").unwrap_err().to_string();
        assert_eq!(e, format!("No server answers at 127.0.0.1, port {port}"));
    }

    #[test]
    fn a_changed_byte_ends_the_line() {
        let key = Key::random().unwrap();
        let (port, server) = echo(&key);
        // Somewhere behind the greeting.
        let (port, _) = between(port, |piece, at| {
            if let Some(b) = 200usize.checked_sub(at).and_then(|i| piece.get_mut(i)) {
                *b ^= 1;
            }
        });
        assert!(talk(port, &key, &[7; 1000]).is_err());
        assert_eq!(server.join().unwrap().unwrap_err().to_string(), "The line was tampered with");
    }

    #[test]
    fn addresses_can_have_a_port() {
        let check = |text: &str, host: &str, port| {
            assert_eq!(address(text), Ok((host.to_owned(), port)), "{text}");
        };
        check(" home.example.org ", "home.example.org", PORT);
        check("flint://home:7000/", "home", 7000);
        check("192.168.1.20", "192.168.1.20", PORT);
        check("192.168.1.20:7000", "192.168.1.20", 7000);
        check("fe80::1", "fe80::1", PORT);
        check("[fe80::1]", "fe80::1", PORT);
        check("[fe80::1]:7000", "fe80::1", 7000);
        assert_eq!(address(" "), Err("The address is missing".into()));
        for text in ["home:", "home:x", "home:0", "home:70000", "a b", "me@home", "[::1]7", ":7"] {
            assert!(address(text).is_err(), "{text}");
        }
    }
}
