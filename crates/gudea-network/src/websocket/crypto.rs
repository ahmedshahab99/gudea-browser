//! First-party Base64 and SHA-1, used only by the WebSocket handshake.
//!
//! **Status: Implemented and tested.** No dependencies, no `unsafe`. These
//! helpers are deliberately small and deterministic: the RFC 6455 handshake
//! needs Base64 of a 16-byte nonce and SHA-1 of a fixed GUID concatenation,
//! nothing more. They are not a general-purpose crypto library.

use super::WebSocketError;

const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encode bytes with standard, padded Base64 (RFC 4648 §4).
pub fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0usize;
    while i + 3 <= input.len() {
        let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8) | input[i + 2] as u32;
        out.push(BASE64_ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(BASE64_ALPHABET[((n >> 12) & 63) as usize] as char);
        out.push(BASE64_ALPHABET[((n >> 6) & 63) as usize] as char);
        out.push(BASE64_ALPHABET[(n & 63) as usize] as char);
        i += 3;
    }
    match input.len() - i {
        1 => {
            let n = (input[i] as u32) << 16;
            out.push(BASE64_ALPHABET[((n >> 18) & 63) as usize] as char);
            out.push(BASE64_ALPHABET[((n >> 12) & 63) as usize] as char);
            out.push_str("==");
        }
        2 => {
            let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8);
            out.push(BASE64_ALPHABET[((n >> 18) & 63) as usize] as char);
            out.push(BASE64_ALPHABET[((n >> 12) & 63) as usize] as char);
            out.push(BASE64_ALPHABET[((n >> 6) & 63) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

/// Decode standard, padded Base64. Strict about length, alphabet and padding
/// bits, so a malformed `Sec-WebSocket-Accept` cannot be silently accepted.
pub fn base64_decode(input: &str) -> Result<Vec<u8>, WebSocketError> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if !bytes.len().is_multiple_of(4) {
        return Err(WebSocketError::InvalidBase64(input.to_string()));
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut i = 0usize;
    while i < bytes.len() {
        let chunk = &bytes[i..i + 4];
        let last = i + 4 == bytes.len();
        let pads = chunk.iter().rev().take_while(|&&b| b == b'=').count();
        if pads > 2 || (pads > 0 && !last) {
            return Err(WebSocketError::InvalidBase64(input.to_string()));
        }
        let mut sextets = [0u8; 4];
        for (j, &b) in chunk.iter().enumerate() {
            sextets[j] = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if j >= 2 && last => 0,
                _ => return Err(WebSocketError::InvalidBase64(input.to_string())),
            };
        }
        // Unused low bits of a partially decoded group must be zero.
        if (pads == 2 && sextets[1] & 0x0f != 0) || (pads == 1 && sextets[2] & 0x03 != 0) {
            return Err(WebSocketError::InvalidBase64(input.to_string()));
        }
        let n = ((sextets[0] as u32) << 18)
            | ((sextets[1] as u32) << 12)
            | ((sextets[2] as u32) << 6)
            | sextets[3] as u32;
        out.push((n >> 16) as u8);
        if pads < 2 {
            out.push((n >> 8) as u8);
        }
        if pads < 1 {
            out.push(n as u8);
        }
        i += 4;
    }
    Ok(out)
}

/// Compute the RFC 3174 SHA-1 message digest (20 bytes).
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut state = [
        0x6745_2301u32,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut block = [0u8; 64];
    let mut used = 0usize;
    for &b in data {
        block[used] = b;
        used += 1;
        if used == 64 {
            compress(&mut state, &block);
            used = 0;
        }
    }
    block[used] = 0x80;
    used += 1;
    if used > 56 {
        for slot in block.iter_mut().skip(used) {
            *slot = 0;
        }
        compress(&mut state, &block);
        used = 0;
    }
    for slot in block.iter_mut().take(56).skip(used) {
        *slot = 0;
    }
    block[56..64].copy_from_slice(&bit_len.to_be_bytes());
    compress(&mut state, &block);

    let mut out = [0u8; 20];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
    let mut w = [0u32; 80];
    for (i, word) in w.iter_mut().enumerate().take(16) {
        let at = i * 4;
        *word = u32::from_be_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]]);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let (mut a, mut b, mut c, mut d, mut e) = (state[0], state[1], state[2], state[3], state[4]);
    for (i, &word) in w.iter().enumerate() {
        let (f, k) = match i {
            0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999),
            20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
            40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
            _ => (b ^ c ^ d, 0xca62_c1d6),
        };
        let temp = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(k)
            .wrapping_add(word);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = temp;
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
}

/// RFC 6455 §4.2.2: SHA-1(base64(key) || magic GUID), as raw bytes.
pub fn sha1_with_key(key: &[u8; 16]) -> [u8; 20] {
    const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let key_base64 = base64_encode(key);
    let mut seed = Vec::with_capacity(key_base64.len() + GUID.len());
    seed.extend_from_slice(key_base64.as_bytes());
    seed.extend_from_slice(GUID);
    sha1(&seed)
}

/// RFC 6455 §4.2.2: Base64(SHA-1(base64(key) || magic GUID)).
pub fn websocket_accept_from_key(key: &[u8; 16]) -> String {
    base64_encode(&sha1_with_key(key))
}

/// RFC 6455 §4.2.2: Base64(SHA-1(key_base64 || magic GUID)).
pub fn websocket_accept(key_base64: &str) -> String {
    const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let mut seed = Vec::with_capacity(key_base64.len() + GUID.len());
    seed.extend_from_slice(key_base64.as_bytes());
    seed.extend_from_slice(GUID);
    base64_encode(&sha1(&seed))
}
