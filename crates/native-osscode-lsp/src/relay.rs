//! `native-osscode-lsp --connect <socket>`: an editor that starts language
//! servers as programs gets one that is a thin relay to a [`crate::Hub`]
//! another program serves on a Unix socket — so the extensions run once, in
//! that program, however many servers the editor starts.

use std::io;
use std::path::Path;

/// Copies stdin to the socket and the socket to stdout until either ends.
#[cfg(unix)]
pub fn relay_to_socket(socket: &Path) -> io::Result<()> {
    use std::io::{Read, Write};

    let stream = std::os::unix::net::UnixStream::connect(socket)?;
    let mut upstream = stream.try_clone()?;
    let to_server = std::thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let copied = io::copy(&mut stdin, &mut upstream);
        // The editor closed its side: tell the hub.
        upstream.shutdown(std::net::Shutdown::Write).ok();
        copied
    });
    let mut downstream = stream;
    let mut stdout = io::stdout().lock();
    let mut buffer = [0u8; 16 * 1024];
    loop {
        let read = downstream.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        stdout.write_all(&buffer[..read])?;
        stdout.flush()?;
    }
    drop(to_server);
    Ok(())
}

#[cfg(not(unix))]
pub fn relay_to_socket(_socket: &Path) -> io::Result<()> {
    Err(io::Error::other("the relay needs Unix sockets"))
}
