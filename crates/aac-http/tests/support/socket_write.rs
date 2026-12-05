use std::{
    io::{self, Write},
    os::unix::net::UnixStream,
};

pub fn write_once(stream: &mut UnixStream, bytes: &[u8]) -> io::Result<()> {
    let written = stream.write(bytes)?;
    if written == bytes.len() {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::WriteZero,
        "short unix socket request write",
    ))
}
