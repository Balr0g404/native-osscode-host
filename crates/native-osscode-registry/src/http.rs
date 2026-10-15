use std::fmt;
use std::io::{self, Write};

/// The HTTP client the embedding editor provides.
///
/// Contract: `GET url`, follow redirects (at most a handful, to `https`
/// URLs only), and write the response body to `sink`. The URLs come from a
/// registry's answers, which a hostile registry controls: a client should
/// refuse addresses on the local machine or its private network
/// (`localhost`, `127.0.0.0/8`, `10.0.0.0/8`, `169.254.0.0/16`, ...) unless
/// the registry itself is configured to be one. A non-2xx status is
/// [`HttpError::Status`]. The client should stop reading once `max_bytes`
/// were written; the registry enforces the limit as well.
pub trait HttpGet: Send + Sync {
    fn get(&self, url: &str, max_bytes: u64, sink: &mut dyn Write) -> Result<(), HttpError>;
}

#[derive(Debug)]
pub enum HttpError {
    /// The server answered with this status.
    Status(u16),
    /// The body is longer than the limit.
    TooLarge {
        limit: u64,
    },
    Io(io::Error),
    Other(String),
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpError::Status(status) => write!(f, "HTTP status {status}"),
            HttpError::TooLarge { limit } => write!(f, "response longer than {limit} bytes"),
            HttpError::Io(error) => write!(f, "network error: {error}"),
            HttpError::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for HttpError {}

/// Refuses to take more than `limit` bytes, and remembers that it did: a
/// client may wrap the error it got, so the flag is what tells.
pub(crate) struct Limited<W> {
    pub inner: W,
    written: u64,
    limit: u64,
    exceeded: bool,
}

impl<W> Limited<W> {
    pub fn new(inner: W, limit: u64) -> Self {
        Self {
            inner,
            written: 0,
            limit,
            exceeded: false,
        }
    }
}

impl<W: Write> Write for Limited<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.written + buffer.len() as u64 > self.limit {
            self.exceeded = true;
            return Err(io::Error::other("response longer than the limit"));
        }
        let count = self.inner.write(buffer)?;
        self.written += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// GETs `url` into `sink`, at most `limit` bytes. Fails with
/// [`HttpError::TooLarge`] when the body is longer, whatever the client
/// made of the write error.
pub(crate) fn fetch<W: Write>(
    http: &dyn HttpGet,
    url: &str,
    limit: u64,
    sink: W,
) -> Result<Limited<W>, HttpError> {
    let mut limited = Limited::new(sink, limit);
    let outcome = http.get(url, limit, &mut limited);
    if limited.exceeded {
        return Err(HttpError::TooLarge { limit });
    }
    outcome.map(|()| limited)
}
