//! Fast streaming 128-bit integrity digest (dual-seed XXH64) with serializable midstate.
//!
//! Used for compressed-archive verification and Codex decoded-prefix binding so CPUs without
//! hardware SHA-NI never livelock inside 1-2 s scan deadlines (REVIEW-aac-codex-decoded-3).
//! Two independent standard XXH64 streams (seeds `0` and `PRIME64_1`) process every byte in a
//! single 32-byte-stripe pass; `finish_hex` binds `(total_len, h0, h1)` with a domain tag via
//! one 39-byte SHA-256 call to emit a 64-character hex digest.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD;

const P1: u64 = 0x9E37_79B1_85EB_CA87;
const P2: u64 = 0xC2B2_AE3D_27D4_EB4F;
const P3: u64 = 0x1656_67B1_9E37_79F9;
const P4: u64 = 0x85EB_CA77_C2B2_AE63;
const P5: u64 = 0x27D4_EB2F_1656_67C5;

const SEED_A: u64 = 0;
const SEED_B: u64 = P1;
const DOMAIN: &[u8; 15] = b"aac-xxh64x2-v1:";
/// Midstate: 4 + 4 lanes and the byte length. Base64 without padding: 96 characters.
const MIDSTATE_BYTES: usize = 32 + 32 + 8;
const MIDSTATE_TEXT_LEN: usize = 96;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DualXxh64 {
    a: [u64; 4],
    b: [u64; 4],
    total_len: u64,
    mem: [u8; 32],
    memsize: u8,
}

impl Default for DualXxh64 {
    fn default() -> Self {
        Self::new()
    }
}

#[inline(always)]
fn init_lanes(seed: u64) -> [u64; 4] {
    [
        seed.wrapping_add(P1).wrapping_add(P2),
        seed.wrapping_add(P2),
        seed,
        seed.wrapping_sub(P1),
    ]
}

#[inline(always)]
fn round(acc: u64, input: u64) -> u64 {
    acc.wrapping_add(input.wrapping_mul(P2))
        .rotate_left(31)
        .wrapping_mul(P1)
}

#[inline(always)]
fn merge_round(mut acc: u64, val: u64) -> u64 {
    acc ^= round(0, val);
    acc.wrapping_mul(P1).wrapping_add(P4)
}

#[inline(always)]
fn avalanche(mut h: u64) -> u64 {
    h ^= h >> 33;
    h = h.wrapping_mul(P2);
    h ^= h >> 29;
    h = h.wrapping_mul(P3);
    h ^= h >> 32;
    h
}

#[inline(always)]
fn read_u64_le(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().expect("8-byte lane"))
}

#[inline(always)]
fn read_u32_le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().expect("4-byte chunk"))
}

fn finish_one(seed: u64, lanes: &[u64; 4], total_len: u64, tail: &[u8]) -> u64 {
    let mut h = if total_len >= 32 {
        let mut h = lanes[0]
            .rotate_left(1)
            .wrapping_add(lanes[1].rotate_left(7))
            .wrapping_add(lanes[2].rotate_left(12))
            .wrapping_add(lanes[3].rotate_left(18));
        h = merge_round(h, lanes[0]);
        h = merge_round(h, lanes[1]);
        h = merge_round(h, lanes[2]);
        merge_round(h, lanes[3])
    } else {
        seed.wrapping_add(P5)
    };
    h = h.wrapping_add(total_len);
    let mut rest = tail;
    while rest.len() >= 8 {
        h ^= round(0, read_u64_le(rest));
        h = h.rotate_left(27).wrapping_mul(P1).wrapping_add(P4);
        rest = &rest[8..];
    }
    if rest.len() >= 4 {
        h ^= u64::from(read_u32_le(rest)).wrapping_mul(P1);
        h = h.rotate_left(23).wrapping_mul(P2).wrapping_add(P3);
        rest = &rest[4..];
    }
    for &byte in rest {
        h ^= u64::from(byte).wrapping_mul(P5);
        h = h.rotate_left(11).wrapping_mul(P1);
    }
    avalanche(h)
}

impl DualXxh64 {
    pub(crate) fn new() -> Self {
        Self {
            a: init_lanes(SEED_A),
            b: init_lanes(SEED_B),
            total_len: 0,
            mem: [0; 32],
            memsize: 0,
        }
    }

    pub(crate) fn total_len(&self) -> u64 {
        self.total_len
    }

    #[inline(always)]
    fn stripe(&mut self, block: &[u8; 32]) {
        let k0 = read_u64_le(&block[0..8]);
        let k1 = read_u64_le(&block[8..16]);
        let k2 = read_u64_le(&block[16..24]);
        let k3 = read_u64_le(&block[24..32]);
        self.a[0] = round(self.a[0], k0);
        self.a[1] = round(self.a[1], k1);
        self.a[2] = round(self.a[2], k2);
        self.a[3] = round(self.a[3], k3);
        self.b[0] = round(self.b[0], k0);
        self.b[1] = round(self.b[1], k1);
        self.b[2] = round(self.b[2], k2);
        self.b[3] = round(self.b[3], k3);
    }

    pub(crate) fn update(&mut self, mut input: &[u8]) {
        self.total_len = self.total_len.wrapping_add(input.len() as u64);
        let filled = usize::from(self.memsize);
        if filled + input.len() < 32 {
            self.mem[filled..filled + input.len()].copy_from_slice(input);
            self.memsize = (filled + input.len()) as u8;
            return;
        }
        if filled > 0 {
            let need = 32 - filled;
            self.mem[filled..32].copy_from_slice(&input[..need]);
            let block = self.mem;
            self.stripe(&block);
            input = &input[need..];
            self.memsize = 0;
        }
        let (chunks, rem) = input.as_chunks::<32>();
        for chunk in chunks {
            self.stripe(chunk);
        }
        if !rem.is_empty() {
            self.mem[..rem.len()].copy_from_slice(rem);
            self.memsize = rem.len() as u8;
        }
    }

    pub(crate) fn finish_u128(&self) -> (u64, u64) {
        let tail = &self.mem[..usize::from(self.memsize)];
        (
            finish_one(SEED_A, &self.a, self.total_len, tail),
            finish_one(SEED_B, &self.b, self.total_len, tail),
        )
    }

    /// 64-character lowercase hex digest binding both 64-bit streams and exact byte length.
    pub(crate) fn finish_hex(&self) -> String {
        let (h0, h1) = self.finish_u128();
        let mut payload = [0u8; DOMAIN.len() + 24];
        payload[..DOMAIN.len()].copy_from_slice(DOMAIN);
        payload[DOMAIN.len()..DOMAIN.len() + 8].copy_from_slice(&self.total_len.to_le_bytes());
        payload[DOMAIN.len() + 8..DOMAIN.len() + 16].copy_from_slice(&h0.to_le_bytes());
        payload[DOMAIN.len() + 16..DOMAIN.len() + 24].copy_from_slice(&h1.to_le_bytes());
        crate::util::sha256_hex(&payload)
    }

    /// The hasher's midstate without its unprocessed tail: both lane sets and the byte length
    /// (72 raw bytes, base64-encoded). It carries no input bytes, so a checkpoint that leaves the
    /// computer holds no decoded log text (R67 deep review, usage privacy). The `total_len % 32`
    /// tail bytes that a stripe has not absorbed yet are read back from the verified decoded copy
    /// on resume ([`DualXxh64::resume`]).
    pub(crate) fn encode_midstate(&self) -> String {
        let mut raw = Vec::with_capacity(MIDSTATE_BYTES);
        for lane in self.a {
            raw.extend_from_slice(&lane.to_le_bytes());
        }
        for lane in self.b {
            raw.extend_from_slice(&lane.to_le_bytes());
        }
        raw.extend_from_slice(&self.total_len.to_le_bytes());
        STANDARD_NO_PAD.encode(&raw)
    }

    /// Whether `encoded` has the tail-free midstate form: exactly 72 raw bytes. The release 67
    /// form (73 bytes plus up to 31 raw tail bytes) is refused, so it is never carried on.
    pub(crate) fn is_midstate(encoded: &str) -> bool {
        encoded.len() == MIDSTATE_TEXT_LEN
            && STANDARD_NO_PAD
                .decode(encoded)
                .is_ok_and(|raw| raw.len() == MIDSTATE_BYTES)
    }

    /// The hasher at `total_len` from a midstate and the `total_len % 32` bytes just before
    /// `total_len`, which the caller reads from a verified copy. The caller still checks the
    /// result's digest against the saved prefix hash, which also covers those tail bytes.
    pub(crate) fn resume(encoded: &str, tail: &[u8]) -> Option<Self> {
        if encoded.len() != MIDSTATE_TEXT_LEN {
            return None;
        }
        let raw = STANDARD_NO_PAD.decode(encoded).ok()?;
        if raw.len() != MIDSTATE_BYTES {
            return None;
        }
        let total_len = read_u64_le(&raw[64..]);
        if total_len % 32 != tail.len() as u64 {
            return None;
        }
        let mut a = [0u64; 4];
        let mut b = [0u64; 4];
        for (i, lane) in a.iter_mut().enumerate() {
            *lane = read_u64_le(&raw[i * 8..]);
        }
        for (i, lane) in b.iter_mut().enumerate() {
            *lane = read_u64_le(&raw[32 + i * 8..]);
        }
        let mut mem = [0u8; 32];
        mem[..tail.len()].copy_from_slice(tail);
        Some(Self {
            a,
            b,
            total_len,
            mem,
            memsize: tail.len() as u8,
        })
    }

    /// How many tail bytes [`DualXxh64::resume`] needs for a midstate at `total_len`.
    pub(crate) fn tail_len(total_len: u64) -> usize {
        (total_len % 32) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xxh64_seed0(bytes: &[u8]) -> u64 {
        let mut h = DualXxh64::new();
        h.update(bytes);
        h.finish_u128().0
    }

    #[test]
    fn matches_official_xxh64_reference_vectors() {
        assert_eq!(xxh64_seed0(b""), 0xEF46_DB37_51D8_E999);
        assert_eq!(xxh64_seed0(b"a"), 0xD24E_C4F1_A98C_6E5B);
        assert_eq!(xxh64_seed0(b"abc"), 0x44BC_2CF5_AD77_0999);
        assert_eq!(
            xxh64_seed0(b"Nobody inspects the spammish repetition"),
            0xFBCE_A83C_8A37_8BF1
        );
        assert_eq!(
            xxh64_seed0(b"The quick brown fox jumps over the lazy dog"),
            0x0B24_2D36_1FDA_71BC
        );

        let mut sanity = vec![0u8; 101];
        let mut byte_gen = 2_654_435_761u32;
        for byte in &mut sanity {
            *byte = (byte_gen >> 24) as u8;
            byte_gen = byte_gen.wrapping_mul(byte_gen);
        }
        assert_eq!(xxh64_seed0(&sanity[..1]), 0x4FCE_394C_C889_52D8);
        assert_eq!(xxh64_seed0(&sanity[..14]), 0xCFFA_8DB8_81BC_3A3D);
        assert_eq!(xxh64_seed0(&sanity[..101]), 0x0EAB_5433_84F8_78AD);
    }

    #[test]
    fn streaming_and_midstate_roundtrip_match_one_shot() {
        let data: Vec<u8> = (0..512usize)
            .map(|i| ((i.wrapping_mul(73) ^ (i >> 3)) & 0xFF) as u8)
            .collect();
        let mut full = DualXxh64::new();
        full.update(&data);
        let expected = full.finish_hex();
        assert_eq!(expected.len(), 64);

        for step in [1, 2, 3, 7, 13, 31, 32, 33, 64, 100] {
            let mut streamed = DualXxh64::new();
            for chunk in data.chunks(step) {
                streamed.update(chunk);
            }
            assert_eq!(streamed.finish_hex(), expected, "step={step}");
        }

        for split in 0..=200 {
            let mut first = DualXxh64::new();
            first.update(&data[..split]);
            let encoded = first.encode_midstate();
            assert!(DualXxh64::is_midstate(&encoded), "split={split}");
            let tail = &data[split - DualXxh64::tail_len(split as u64)..split];
            let mut resumed = DualXxh64::resume(&encoded, tail).expect("valid state");
            assert_eq!(resumed.total_len(), split as u64);
            assert_eq!(resumed.finish_hex(), first.finish_hex());
            resumed.update(&data[split..]);
            assert_eq!(resumed.finish_hex(), expected, "split={split}");
        }
    }

    #[test]
    fn single_bit_flip_anywhere_changes_digest_and_bad_state_is_rejected() {
        let data: Vec<u8> = (0..4096usize).map(|i| (i.wrapping_mul(31) % 251) as u8).collect();
        let mut base = DualXxh64::new();
        base.update(&data);
        let base_hex = base.finish_hex();

        for pos in [0, 1, 31, 32, 1024, 2048, 4095] {
            let mut mutated = data.clone();
            mutated[pos] ^= 0x01;
            let mut h = DualXxh64::new();
            h.update(&mutated);
            assert_ne!(h.finish_hex(), base_hex, "bit flip at {pos} detected");
        }

        assert!(DualXxh64::resume("", &[]).is_none());
        assert!(DualXxh64::resume("not valid base64!!!", &[]).is_none());
        let mut five = DualXxh64::new();
        five.update(&data[..37]);
        let encoded = five.encode_midstate();
        // The tail must be exactly `total_len % 32` bytes.
        assert!(DualXxh64::resume(&encoded, &data[33..37]).is_none());
        assert!(DualXxh64::resume(&encoded, &data[31..37]).is_none());
        assert!(DualXxh64::resume(&encoded, &data[32..37]).is_some());
        // A wrong tail byte resumes, but its digest no longer matches the saved prefix hash.
        let mut wrong = data[32..37].to_vec();
        wrong[4] ^= 1;
        let resumed = DualXxh64::resume(&encoded, &wrong).expect("shape is valid");
        assert_ne!(resumed.finish_hex(), five.finish_hex());
    }

    /// R67 deep review (usage privacy): the release 67 state appended the hasher's unprocessed
    /// tail, up to 31 raw decoded bytes. The midstate never holds input bytes, and the old form
    /// (73 bytes plus the tail) is not accepted as one.
    #[test]
    fn the_midstate_holds_no_input_bytes_and_refuses_the_release_67_form() {
        let marker = b"PRIVATE-TAIL-MARKER";
        for split in 0..64usize {
            let mut input = vec![b'q'; split];
            input.extend_from_slice(marker);
            let mut hasher = DualXxh64::new();
            hasher.update(&input);
            let encoded = hasher.encode_midstate();
            let raw = STANDARD_NO_PAD.decode(&encoded).expect("base64");
            assert_eq!(raw.len(), MIDSTATE_BYTES);
            assert!(
                !raw.windows(marker.len()).any(|w| w == marker),
                "midstate carries input bytes at split={split}"
            );
            let mut old = raw.clone();
            let tail_len = DualXxh64::tail_len(input.len() as u64);
            old.push(tail_len as u8);
            old.extend_from_slice(&input[input.len() - tail_len..]);
            assert!(!DualXxh64::is_midstate(&STANDARD_NO_PAD.encode(&old)));
            assert!(DualXxh64::resume(&STANDARD_NO_PAD.encode(&old), &[]).is_none());
        }
    }
}
