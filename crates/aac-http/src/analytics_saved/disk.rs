use super::MAX_RAW;
use aac_store::msgpack;
use std::io::{BufReader, Read, Write};

const MAP_START: [u8; 4] = *b"\x84\xa2at";
const FILTER_KEY: [u8; 7] = *b"\xa6filter";
const RAW_KEY: [u8; 4] = *b"\xa3raw";
const VERSION_KEY: [u8; 8] = *b"\xa7version";
const MAX_TEXT: usize = 4096;

pub(super) struct Disk {
    pub(super) version: String,
    pub(super) at: i64,
    pub(super) raw: Vec<u8>,
}

pub(super) fn compress(filter: &str, version: &str, at: i64, raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() > MAX_RAW || filter.len() > MAX_TEXT || version.len() > MAX_TEXT {
        return None;
    }
    let mut out = zstd::stream::write::Encoder::new(Vec::new(), 1).ok()?;
    out.write_all(&MAP_START).ok()?;
    out.write_all(&msgpack::to_bytes(&at).ok()?).ok()?;
    out.write_all(&FILTER_KEY).ok()?;
    out.write_all(&msgpack::to_bytes(&filter).ok()?).ok()?;
    out.write_all(&RAW_KEY).ok()?;

    let len = raw.len();
    if len < 16 {
        out.write_all(&[0x90 | u8::try_from(len).ok()?]).ok()?;
    } else if let Ok(short) = u16::try_from(len) {
        out.write_all(&[0xdc]).ok()?;
        out.write_all(&short.to_be_bytes()).ok()?;
    } else {
        out.write_all(&[0xdd]).ok()?;
        out.write_all(&u32::try_from(len).ok()?.to_be_bytes())
            .ok()?;
    }
    let mut bytes = [0; 8192];
    for chunk in raw.chunks(bytes.len() / 2) {
        let mut used = 0;
        for &byte in chunk {
            if byte >= 0x80 {
                bytes[used] = 0xcc;
                used += 1;
            }
            bytes[used] = byte;
            used += 1;
        }
        out.write_all(&bytes[..used]).ok()?;
    }
    out.write_all(&VERSION_KEY).ok()?;
    out.write_all(&msgpack::to_bytes(&version).ok()?).ok()?;
    out.finish().ok()
}

pub(super) fn decompress(packed: &[u8], expected_filter: &str) -> Option<Disk> {
    let mut decoder = zstd::stream::read::Decoder::new(packed).ok()?;
    decoder.window_log_max(25).ok()?;
    let mut input = BufReader::new(decoder);
    if read::<4>(&mut input)? != MAP_START {
        return None;
    }
    let at = read_timestamp(&mut input)?;
    if read::<7>(&mut input)? != FILTER_KEY {
        return None;
    }
    let filter = read_text(&mut input)?;
    if filter != expected_filter || read::<4>(&mut input)? != RAW_KEY {
        return None;
    }
    let len = match read::<1>(&mut input)?[0] {
        tag @ 0x90..=0x9f => usize::from(tag & 0x0f),
        0xdc => {
            let num = usize::from(u16::from_be_bytes(read(&mut input)?));
            (num >= 16).then_some(num)?
        }
        0xdd => {
            let num = usize::try_from(u32::from_be_bytes(read(&mut input)?)).ok()?;
            (num > usize::from(u16::MAX)).then_some(num)?
        }
        _ => return None,
    };
    if len > MAX_RAW {
        return None;
    }
    let mut raw = Vec::with_capacity(len);
    for _ in 0..len {
        let byte = match read::<1>(&mut input)?[0] {
            byte @ 0..=0x7f => byte,
            0xcc => {
                let byte = read::<1>(&mut input)?[0];
                (byte >= 0x80).then_some(byte)?
            }
            _ => return None,
        };
        raw.push(byte);
    }
    if read::<8>(&mut input)? != VERSION_KEY {
        return None;
    }
    let version = read_text(&mut input)?;
    if input.read(&mut [0; 1]).ok()? != 0 {
        return None;
    }
    Some(Disk { version, at, raw })
}

fn read<const N: usize>(input: &mut impl Read) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

fn read_timestamp(input: &mut impl Read) -> Option<i64> {
    let mut bytes = [0; 9];
    bytes[0] = read::<1>(input)?[0];
    let tail = match bytes[0] {
        0..=0x7f | 0xe0..=0xff => 0,
        0xcc | 0xd0 => 1,
        0xcd | 0xd1 => 2,
        0xce | 0xd2 => 4,
        0xcf | 0xd3 => 8,
        _ => return None,
    };
    input.read_exact(&mut bytes[1..1 + tail]).ok()?;
    msgpack::from_bytes(&bytes[..1 + tail]).ok()
}

fn read_text(input: &mut impl Read) -> Option<String> {
    let len = match read::<1>(input)?[0] {
        tag @ 0xa0..=0xbf => usize::from(tag & 0x1f),
        0xd9 => {
            let num = usize::from(read::<1>(input)?[0]);
            (num >= 32).then_some(num)?
        }
        0xda => {
            let num = usize::from(u16::from_be_bytes(read(input)?));
            (256..=MAX_TEXT).contains(&num).then_some(num)?
        }
        _ => return None,
    };
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}
