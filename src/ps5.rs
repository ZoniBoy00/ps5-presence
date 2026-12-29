//! Client for the RPC server of etaHEN (`Discord_RPC.c`) and nexHEN (`rpcsrv`), and
//! for PS5 Presence Server, which also sends a line as soon as the title changes.
//!
//! All send one line every 10 seconds: a title ID or `No game running.`, and etaHEN
//! and PS5 Presence Server also `Failed to get title ID.`. etaHEN serves a single
//! client at a time and only notices that a client has gone when a write to it fails,
//! so a reconnect can legitimately stay silent for a while.

use std::{
    io::{ErrorKind, Read},
    net::{TcpStream, ToSocketAddrs},
    sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    time::{Duration, Instant},
};

const MAX_LINE: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Idle,
    Title(String),
    /// The console is there but could not name the title right now.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Connecting,
    /// The TCP connection is open, nothing has been received yet.
    Connected,
    Message(Message),
    Disconnected(Loss),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Loss {
    /// The console is on, but nothing listens on the port.
    Refused,
    /// The address has no meaning on this network.
    Unresolved(String),
    /// Nothing answers at the address.
    Unreachable(String),
    /// An open connection ended or went silent.
    Dropped(String),
}

impl std::fmt::Display for Loss {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Refused => {
                f.write_str("The console answered, but its Discord RPC server is not running")
            }
            Self::Unresolved(text) | Self::Unreachable(text) | Self::Dropped(text) => {
                f.write_str(text)
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub connect: Duration,
    /// How often the worker looks for a changed target.
    pub poll: Duration,
    /// Silence after which the connection counts as dead.
    pub silence: Duration,
    pub retry: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(4),
            poll: Duration::from_millis(500),
            silence: Duration::from_secs(35),
            retry: Duration::from_secs(5),
        }
    }
}

pub fn parse_line(line: &str) -> Message {
    let line = line.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    if line.starts_with("No game running") {
        Message::Idle
    } else if (4..=16).contains(&line.len()) && line.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Message::Title(line.to_ascii_uppercase())
    } else {
        Message::Unknown
    }
}

/// Reassembles lines from a TCP stream, which may split or merge them freely.
#[derive(Default)]
pub struct LineBuffer(Vec<u8>);

impl LineBuffer {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Message> {
        self.0.extend_from_slice(bytes);
        let mut messages = Vec::new();
        while let Some(end) = self.0.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.0.drain(..=end).collect();
            messages.push(parse_line(&String::from_utf8_lossy(&line)));
        }
        if self.0.len() > MAX_LINE {
            self.0.clear();
        }
        messages
    }
}

/// Returns `None` when no host is set.
pub fn target(host: &str, port: u16) -> Option<(String, u16)> {
    let host = host.trim();
    (!host.is_empty()).then(|| (host.to_owned(), port))
}

pub type Target = Option<(String, u16)>;

/// Runs until `targets` is closed. A new target drops the current connection.
pub fn run(targets: Receiver<Target>, timing: Timing, mut emit: impl FnMut(Event)) {
    let Ok(mut target) = targets.recv() else {
        return;
    };
    loop {
        let Some((host, port)) = target.clone() else {
            match targets.recv() {
                Ok(next) => target = next,
                Err(_) => return,
            }
            continue;
        };

        emit(Event::Connecting);
        let error = match connect(&host, port, timing) {
            Ok(stream) => {
                emit(Event::Connected);
                match read(stream, &targets, timing, &mut emit) {
                    End::Lost(error) => error,
                    End::Retarget(next) => {
                        target = next;
                        continue;
                    }
                    End::Quit => return,
                }
            }
            Err(error) => error,
        };
        emit(Event::Disconnected(error));

        match targets.recv_timeout(timing.retry) {
            Ok(next) => target = next,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn connect(host: &str, port: u16, timing: Timing) -> Result<TcpStream, Loss> {
    let addresses = (host, port)
        .to_socket_addrs()
        .map_err(|_| Loss::Unresolved(format!("Can't find {host} on the network")))?;
    let mut last = Loss::Unresolved(format!("Can't find {host} on the network"));
    for address in addresses {
        match TcpStream::connect_timeout(&address, timing.connect) {
            Ok(stream) => {
                stream
                    .set_read_timeout(Some(timing.poll))
                    .map_err(|e| Loss::Dropped(e.to_string()))?;
                return Ok(stream);
            }
            Err(e) => {
                last = match e.kind() {
                    ErrorKind::ConnectionRefused => Loss::Refused,
                    // Windows and routers word the same silence differently.
                    ErrorKind::TimedOut
                    | ErrorKind::HostUnreachable
                    | ErrorKind::NetworkUnreachable => {
                        Loss::Unreachable(format!("No answer from {host}"))
                    }
                    _ => Loss::Unreachable(format!("Can't reach {host}: {e}")),
                }
            }
        }
    }
    Err(last)
}

enum End {
    Lost(Loss),
    Retarget(Target),
    Quit,
}

fn dropped(text: &str) -> End {
    End::Lost(Loss::Dropped(text.into()))
}

fn read(
    mut stream: TcpStream,
    targets: &Receiver<Target>,
    timing: Timing,
    emit: &mut impl FnMut(Event),
) -> End {
    let mut lines = LineBuffer::default();
    let mut chunk = [0; 512];
    let mut last_data = Instant::now();
    loop {
        match targets.try_recv() {
            Ok(next) => return End::Retarget(next),
            Err(TryRecvError::Disconnected) => return End::Quit,
            Err(TryRecvError::Empty) => {}
        }
        match stream.read(&mut chunk) {
            Ok(0) => return dropped("The console closed the connection"),
            Ok(n) => {
                last_data = Instant::now();
                for message in lines.push(&chunk[..n]) {
                    emit(Event::Message(message));
                }
            }
            // Windows reports a read timeout as TimedOut, Unix as WouldBlock.
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                ) =>
            {
                if last_data.elapsed() >= timing.silence {
                    return dropped("The console went silent");
                }
            }
            Err(e) if e.kind() == ErrorKind::ConnectionReset => {
                return dropped("The console closed the connection");
            }
            Err(e) => return dropped(&format!("Connection lost: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_line_the_server_sends() {
        assert_eq!(parse_line("No game running.\n"), Message::Idle);
        assert_eq!(parse_line("Failed to get title ID.\n"), Message::Unknown);
        assert_eq!(
            parse_line("PPSA01284\r\n"),
            Message::Title("PPSA01284".into())
        );
    }

    #[test]
    fn rejects_ids_that_could_alter_a_url() {
        for line in ["../../x", "CUSA0&a=b", "", "CUSA 0158", "ÄÄÄÄÄ"] {
            assert_eq!(parse_line(line), Message::Unknown, "{line:?}");
        }
    }

    #[test]
    fn reassembles_split_and_merged_lines() {
        let mut lines = LineBuffer::default();
        assert_eq!(lines.push(b"CUSA0"), []);
        assert_eq!(
            lines.push(b"1589\nNo game running.\nPPSA"),
            [Message::Title("CUSA01589".into()), Message::Idle]
        );
        assert_eq!(lines.push(b"01284\n"), [Message::Title("PPSA01284".into())]);
    }

    #[test]
    fn drops_an_endless_line() {
        let mut lines = LineBuffer::default();
        lines.push(&[b'A'; MAX_LINE + 1]);
        assert_eq!(
            lines.push(b"CUSA01589\n"),
            [Message::Title("CUSA01589".into())]
        );
    }
}
