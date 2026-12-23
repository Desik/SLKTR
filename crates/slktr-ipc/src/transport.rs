//! Non-blocking streams, listeners and newline framing shared by server and client.
//!
//! Everything polls: named pipes have no I/O timeouts, and polling lets one code path enforce
//! deadlines and the server's stop flag on every platform.

use crate::{Endpoint, IpcError, MAX_FRAME_BYTES};
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) use sys::Unlink;

const READ_CHUNK: usize = 8 * 1024;

/// Windows retries a refused loopback connect for ~2 s, so this is what "not running" costs.
const LOOPBACK_CONNECT: Duration = Duration::from_millis(500);
const REMOTE_CONNECT: Duration = Duration::from_secs(3);

/// A non-blocking connection over either transport.
pub(crate) enum Stream {
    Local(sys::Stream),
    Tcp(TcpStream),
}

impl Stream {
    pub(crate) fn connect(endpoint: &Endpoint) -> Result<Self, IpcError> {
        sys::Stream::connect(endpoint).map(Self::Local)
    }

    pub(crate) fn connect_tcp(addr: SocketAddr) -> Result<Self, IpcError> {
        let loopback = addr.ip().is_loopback();
        let timeout = if loopback {
            LOOPBACK_CONNECT
        } else {
            REMOTE_CONNECT
        };
        let stream =
            TcpStream::connect_timeout(&addr, timeout).map_err(|error| match error.kind() {
                io::ErrorKind::ConnectionRefused => IpcError::NotRunning,
                io::ErrorKind::TimedOut if loopback => IpcError::NotRunning,
                io::ErrorKind::TimedOut => IpcError::Timeout(timeout),
                _ => IpcError::Io(error),
            })?;
        Self::tcp(stream).map_err(IpcError::Io)
    }

    fn tcp(stream: TcpStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        stream.set_nodelay(true)?;
        Ok(Self::Tcp(stream))
    }

    /// `None` when nothing is waiting, `Some(0)` when the peer is gone.
    fn try_read(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        match self {
            Self::Local(stream) => stream.try_read(buf),
            Self::Tcp(stream) => match stream.read(buf) {
                Ok(read) => Ok(Some(read)),
                Err(error) => match error.kind() {
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(None),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted => {
                        Ok(Some(0))
                    }
                    _ => Err(error),
                },
            },
        }
    }

    /// Returns 0 when the send buffer is full.
    fn try_write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Local(stream) => stream.try_write(buf),
            Self::Tcp(stream) => match stream.write(buf) {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) =>
                {
                    Ok(0)
                }
                other => other,
            },
        }
    }
}

pub(crate) enum Listener {
    Local(sys::Listener),
    Tcp(TcpListener),
}

impl Listener {
    pub(crate) fn bind(endpoint: &Endpoint) -> Result<sys::Listener, IpcError> {
        sys::Listener::bind(endpoint)
    }

    /// Also returns the address actually bound.
    pub(crate) fn bind_tcp(addr: SocketAddr) -> Result<(Self, SocketAddr), IpcError> {
        let listener = TcpListener::bind(addr).map_err(|error| match error.kind() {
            io::ErrorKind::AddrInUse => IpcError::AddressInUse(addr),
            _ => IpcError::Io(error),
        })?;
        listener.set_nonblocking(true).map_err(IpcError::Io)?;
        let bound = listener.local_addr().map_err(IpcError::Io)?;
        Ok((Self::Tcp(listener), bound))
    }

    /// Fails with `WouldBlock` when no client is waiting.
    pub(crate) fn accept(&self) -> io::Result<Stream> {
        match self {
            Self::Local(listener) => listener.accept().map(Stream::Local),
            // Whether accepted sockets inherit non-blocking mode differs between platforms.
            Self::Tcp(listener) => Stream::tcp(listener.accept()?.0),
        }
    }
}

/// Sleep that starts short so busy exchanges stay fast and grows so idle ones cost little.
pub(crate) struct Backoff(Duration);

impl Backoff {
    const MIN: Duration = Duration::from_millis(1);
    const MAX: Duration = Duration::from_millis(20);

    pub(crate) fn new() -> Self {
        Self(Self::MIN)
    }

    pub(crate) fn sleep(&mut self) {
        thread::sleep(self.0);
        self.0 = (self.0 * 2).min(Self::MAX);
    }

    pub(crate) fn reset(&mut self) {
        self.0 = Self::MIN;
    }
}

#[derive(Debug)]
pub(crate) enum FrameError {
    Closed,
    TooLarge,
    TimedOut,
    Stopped,
    Io(io::Error),
}

/// Why a wait must end, checked between polls.
#[derive(Clone, Copy)]
pub(crate) struct Limit<'a> {
    pub deadline: Option<Instant>,
    pub stop: Option<&'a AtomicBool>,
}

impl Limit<'_> {
    fn check(&self) -> Result<(), FrameError> {
        if self.stop.is_some_and(|stop| stop.load(Ordering::Acquire)) {
            Err(FrameError::Stopped)
        } else if self.deadline.is_some_and(|end| Instant::now() >= end) {
            Err(FrameError::TimedOut)
        } else {
            Ok(())
        }
    }
}

/// Splits incoming bytes into lines, never holding much more than one frame plus one chunk.
#[derive(Default)]
struct LineBuffer {
    data: Vec<u8>,
    /// Prefix already known to hold no newline, so it is not searched twice.
    scanned: usize,
}

impl LineBuffer {
    /// The next non-blank line without its `\n` or `\r\n`, or `None` until more bytes arrive.
    fn next_line(&mut self) -> Result<Option<Vec<u8>>, FrameError> {
        loop {
            let Some(found) = self.data[self.scanned..].iter().position(|&b| b == b'\n') else {
                self.scanned = self.data.len();
                // One byte of slack for the `\r` of a `\r\n` that has not fully arrived.
                return if self.data.len() > MAX_FRAME_BYTES + 1 {
                    Err(FrameError::TooLarge)
                } else {
                    Ok(None)
                };
            };
            let end = self.scanned + found;
            let mut line: Vec<u8> = self.data.drain(..=end).collect();
            self.scanned = 0;
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.len() > MAX_FRAME_BYTES {
                return Err(FrameError::TooLarge);
            }
            if !line.trim_ascii().is_empty() {
                return Ok(Some(line));
            }
        }
    }
}

pub(crate) struct Framed {
    stream: Stream,
    lines: LineBuffer,
}

impl Framed {
    pub(crate) fn new(stream: Stream) -> Self {
        Self {
            stream,
            lines: LineBuffer::default(),
        }
    }

    pub(crate) fn read_frame(&mut self, limit: Limit<'_>) -> Result<Vec<u8>, FrameError> {
        let mut chunk = [0; READ_CHUNK];
        let mut backoff = Backoff::new();
        loop {
            // Checked before buffered lines too, so pipelined requests cannot outlast a stop.
            limit.check()?;
            if let Some(line) = self.lines.next_line()? {
                return Ok(line);
            }
            match self.stream.try_read(&mut chunk).map_err(FrameError::Io)? {
                Some(0) => return Err(FrameError::Closed),
                Some(read) => {
                    self.lines.data.extend_from_slice(&chunk[..read]);
                    backoff.reset();
                }
                None => backoff.sleep(),
            }
        }
    }

    /// `frame` includes its newline. The limit only matters while bytes remain, so a response
    /// that fits the pipe buffer is still delivered during shutdown.
    pub(crate) fn write_frame(
        &mut self,
        mut frame: &[u8],
        limit: Limit<'_>,
    ) -> Result<(), FrameError> {
        let mut backoff = Backoff::new();
        while !frame.is_empty() {
            let written = self.stream.try_write(frame).map_err(|error| {
                if matches!(
                    error.kind(),
                    io::ErrorKind::BrokenPipe
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionAborted
                ) {
                    FrameError::Closed
                } else {
                    FrameError::Io(error)
                }
            })?;
            frame = &frame[written..];
            if frame.is_empty() {
                break;
            }
            limit.check()?;
            if written == 0 {
                backoff.sleep();
            } else {
                backoff.reset();
            }
        }
        Ok(())
    }

    /// Tells a TCP peer that nothing more follows. False for local streams, which cannot
    /// half-close and do not need to: closing one keeps what was written readable.
    pub(crate) fn end_output(&mut self) -> bool {
        let Stream::Tcp(stream) = &self.stream else {
            return false;
        };
        // A failure means the peer is already gone.
        let _ = stream.shutdown(Shutdown::Write);
        true
    }

    /// Call before dropping a connection the server ends itself. Closing a TCP socket with
    /// unread input sends a reset, which can destroy the response still on its way.
    pub(crate) fn finish(&mut self, limit: Limit<'_>) {
        if self.end_output() {
            self.drain(limit);
        }
    }

    /// Discards input until the peer closes or pauses, so a peer still writing can finish and
    /// then read what we answered.
    pub(crate) fn drain(&mut self, limit: Limit<'_>) {
        const QUIET: Duration = Duration::from_millis(100);
        let mut chunk = [0; READ_CHUNK];
        let mut backoff = Backoff::new();
        let mut last_data = Instant::now();
        while limit.check().is_ok() && last_data.elapsed() < QUIET {
            match self.stream.try_read(&mut chunk) {
                Ok(Some(0)) | Err(_) => return,
                Ok(Some(_)) => {
                    last_data = Instant::now();
                    backoff.reset();
                }
                Ok(None) => backoff.sleep(),
            }
        }
    }
}

#[cfg(windows)]
mod sys {
    use super::{Duration, Endpoint, Instant, IpcError, io, thread};
    use interprocess::ConnectWaitMode;
    use interprocess::os::windows::named_pipe::{
        DuplexPipeStream, PipeListener, PipeListenerOptions, pipe_mode::Bytes,
    };
    use std::io::{Read, Write};

    // The interprocess `local_socket` layer is bypassed on purpose: it fixes the pipe buffers at
    // 512 bytes and ignores the connect wait mode, blocking forever on a busy pipe.
    const PIPE_BUFFER: u32 = 64 * 1024;
    const WRITE_CHUNK: usize = 16 * 1024;
    const BUSY_WAIT: Duration = Duration::from_secs(1);

    fn path(endpoint: &Endpoint) -> String {
        format!(r"\\.\pipe\{}", endpoint.address())
    }

    pub(crate) struct Stream(DuplexPipeStream<Bytes>);

    impl Stream {
        fn new(pipe: DuplexPipeStream<Bytes>) -> io::Result<Self> {
            let stream = Self(pipe);
            stream.0.set_nonblocking(true)?;
            Ok(stream)
        }

        pub(crate) fn connect(endpoint: &Endpoint) -> Result<Self, IpcError> {
            let path = path(endpoint);
            let started = Instant::now();
            loop {
                match DuplexPipeStream::<Bytes>::connect_by_path_with_wait_mode(
                    path.as_str(),
                    ConnectWaitMode::Timeout(Duration::ZERO),
                ) {
                    Ok(pipe) => return Self::new(pipe).map_err(IpcError::Io),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        return Err(IpcError::NotRunning);
                    }
                    // Every instance is taken until the server's next accept.
                    Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                        if started.elapsed() >= BUSY_WAIT {
                            return Err(IpcError::Timeout(BUSY_WAIT));
                        }
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(error) => return Err(IpcError::Io(error)),
                }
            }
        }

        /// `None` when nothing is waiting, `Some(0)` when the peer is gone.
        pub(crate) fn try_read(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
            match (&self.0).read(buf) {
                Ok(0) => {}
                Ok(read) => return Ok(Some(read)),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(Some(0)),
                Err(error) => return Err(error),
            }
            // An empty pipe and a closed one both read as zero bytes. Only the closed one
            // refuses a zero-length write.
            if (&self.0).write(&[]).is_ok() {
                return Ok(None);
            }
            // The peer may have written and closed between those two calls.
            Ok(Some((&self.0).read(buf).unwrap_or(0)))
        }

        /// Returns 0 when the pipe buffer is full.
        pub(crate) fn try_write(&mut self, buf: &[u8]) -> io::Result<usize> {
            // A non-blocking pipe write is all or nothing, so shrink until it fits.
            let mut len = buf.len().min(WRITE_CHUNK);
            loop {
                match (&self.0).write(&buf[..len]) {
                    Ok(0) if len > 1 => len /= 2,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(0),
                    other => return other,
                }
            }
        }
    }

    impl Drop for Stream {
        fn drop(&mut self) {
            // Closing keeps unread data readable by the peer. Without this, interprocess hands
            // the handle to a background flush that a peer which never reads stalls forever.
            self.0.assume_flushed();
        }
    }

    pub(crate) struct Listener(PipeListener<Bytes, Bytes>);

    impl Listener {
        pub(crate) fn bind(endpoint: &Endpoint) -> Result<Self, IpcError> {
            PipeListenerOptions::new()
                .path(path(endpoint).as_str())
                .nonblocking(true)
                .input_buffer_size_hint(PIPE_BUFFER)
                .output_buffer_size_hint(PIPE_BUFFER)
                .create_duplex::<Bytes>()
                .map(Self)
                // The first-instance flag reports a taken name as access denied.
                .map_err(|error| match error.kind() {
                    io::ErrorKind::PermissionDenied => IpcError::AlreadyRunning,
                    _ => IpcError::Io(error),
                })
        }

        /// Fails with `WouldBlock` when no client is waiting.
        pub(crate) fn accept(&self) -> io::Result<Stream> {
            Stream::new(self.0.accept()?)
        }
    }

    /// Removes what [`Listener::bind`] left on disk. Pipe names vanish with their last handle,
    /// so there is nothing to do here.
    pub(crate) struct Unlink;

    impl Unlink {
        pub(crate) fn run(&self) {}
    }

    impl Listener {
        pub(crate) fn unlinker(&self) -> Unlink {
            Unlink
        }
    }
}

#[cfg(unix)]
mod sys {
    use super::{Endpoint, IpcError, io};
    use std::fs;
    use std::io::{Read, Write};
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;

    pub(crate) struct Stream(UnixStream);

    impl Stream {
        fn new(stream: UnixStream) -> io::Result<Self> {
            stream.set_nonblocking(true)?;
            Ok(Self(stream))
        }

        pub(crate) fn connect(endpoint: &Endpoint) -> Result<Self, IpcError> {
            UnixStream::connect(endpoint.address())
                .and_then(Self::new)
                .map_err(|error| match error.kind() {
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
                        IpcError::NotRunning
                    }
                    _ => IpcError::Io(error),
                })
        }

        /// `None` when nothing is waiting, `Some(0)` when the peer is gone.
        pub(crate) fn try_read(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
            match self.0.read(buf) {
                Ok(read) => Ok(Some(read)),
                Err(error) => match error.kind() {
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(None),
                    io::ErrorKind::ConnectionReset => Ok(Some(0)),
                    _ => Err(error),
                },
            }
        }

        /// Returns 0 when the socket buffer is full.
        pub(crate) fn try_write(&mut self, buf: &[u8]) -> io::Result<usize> {
            match self.0.write(buf) {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) =>
                {
                    Ok(0)
                }
                other => other,
            }
        }
    }

    /// The socket file this server created, so that only that file is ever removed.
    #[derive(Clone)]
    pub(crate) struct Unlink {
        path: PathBuf,
        identity: (u64, u64),
    }

    impl Unlink {
        pub(crate) fn run(&self) {
            if fs::symlink_metadata(&self.path)
                .is_ok_and(|meta| (meta.dev(), meta.ino()) == self.identity)
            {
                // Best effort: a leftover socket is detected as stale by the next start.
                let _ = fs::remove_file(&self.path);
            }
        }
    }

    pub(crate) struct Listener {
        listener: UnixListener,
        unlink: Unlink,
    }

    impl Listener {
        pub(crate) fn bind(endpoint: &Endpoint) -> Result<Self, IpcError> {
            let path = PathBuf::from(endpoint.address());
            remove_stale(&path)?;
            let listener = UnixListener::bind(&path).map_err(|error| match error.kind() {
                io::ErrorKind::AddrInUse => IpcError::AlreadyRunning,
                _ => IpcError::Io(error),
            })?;
            let meta = fs::symlink_metadata(&path).map_err(IpcError::Io)?;
            let this = Self {
                listener,
                unlink: Unlink {
                    identity: (meta.dev(), meta.ino()),
                    path,
                },
            };
            let configured =
                fs::set_permissions(&this.unlink.path, fs::Permissions::from_mode(0o600))
                    .and_then(|()| this.listener.set_nonblocking(true));
            if let Err(error) = configured {
                this.unlink.run();
                return Err(IpcError::Io(error));
            }
            Ok(this)
        }

        /// Fails with `WouldBlock` when no client is waiting.
        pub(crate) fn accept(&self) -> io::Result<Stream> {
            Stream::new(self.listener.accept()?.0)
        }

        pub(crate) fn unlinker(&self) -> Unlink {
            self.unlink.clone()
        }
    }

    fn remove_stale(path: &std::path::Path) -> Result<(), IpcError> {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(IpcError::Io(error)),
        };
        match UnixStream::connect(path) {
            Ok(_) => Err(IpcError::AlreadyRunning),
            Err(error)
                if error.kind() == io::ErrorKind::ConnectionRefused
                    && meta.file_type().is_socket() =>
            {
                fs::remove_file(path).map_err(IpcError::Io)
            }
            Err(_) if !meta.file_type().is_socket() => Err(IpcError::InvalidEndpoint(format!(
                "{} exists and is not a socket",
                path.display()
            ))),
            Err(error) => Err(IpcError::Io(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_split_and_capped() {
        let mut lines = LineBuffer::default();
        lines.data.extend_from_slice(b"\r\n  \none\r\ntwo\nthr");
        assert_eq!(lines.next_line().ok().flatten(), Some(b"one".to_vec()));
        assert_eq!(lines.next_line().ok().flatten(), Some(b"two".to_vec()));
        assert!(matches!(lines.next_line(), Ok(None)));

        lines.data = vec![b'x'; MAX_FRAME_BYTES];
        lines.data.extend_from_slice(b"\r\n");
        lines.scanned = 0;
        assert!(matches!(lines.next_line(), Ok(Some(line)) if line.len() == MAX_FRAME_BYTES));

        lines.data = vec![b'x'; MAX_FRAME_BYTES + 2];
        assert!(matches!(lines.next_line(), Err(FrameError::TooLarge)));
    }
}
