//! Save to File formats. The engine gives 16-bit little-endian mono; the
//! G.711 encoders are the CCITT reference (Sun's g711.c), integer only.

/// `name` is one of the Save to File menu's values.
pub fn encode(name: &str, pcm: &[u8], rate: u32) -> Option<Vec<u8>> {
    let s: Vec<i16> = pcm
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    Some(match name {
        "wav" => ss_rs_ng::wav(pcm, rate),
        "wav8" => wave(1, 8, rate, &s.iter().map(|&v| ((v >> 8) + 128) as u8).collect::<Vec<_>>()),
        "mulaw-wav" => wave(7, 8, rate, &s.iter().map(|&v| ulaw(v)).collect::<Vec<_>>()),
        "alaw-wav" => wave(6, 8, rate, &s.iter().map(|&v| alaw(v)).collect::<Vec<_>>()),
        "au" => au(rate, &s.iter().map(|&v| ulaw(v)).collect::<Vec<_>>()),
        "pcm" => pcm.to_vec(),
        "mulaw" => s.iter().map(|&v| ulaw(v)).collect(),
        "alaw" => s.iter().map(|&v| alaw(v)).collect(),
        _ => return None,
    })
}

/// An 8-bit mono RIFF/WAVE: PCM (1), A-law (6) or µ-law (7). The companded
/// ones carry the 18-byte `fmt ` and the `fact` chunk the format requires.
fn wave(tag: u16, bits: u16, rate: u32, data: &[u8]) -> Vec<u8> {
    let pcm = tag == 1;
    let fmt_len: u32 = if pcm { 16 } else { 18 };
    let fact_len: u32 = if pcm { 0 } else { 12 };
    let mut v = Vec::with_capacity(58 + data.len());
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(4 + 8 + fmt_len + fact_len + 8 + data.len() as u32).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&fmt_len.to_le_bytes());
    v.extend_from_slice(&tag.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * bits as u32 / 8).to_le_bytes());
    v.extend_from_slice(&(bits / 8).to_le_bytes());
    v.extend_from_slice(&bits.to_le_bytes());
    if !pcm {
        v.extend_from_slice(&0u16.to_le_bytes());
        v.extend_from_slice(b"fact");
        v.extend_from_slice(&4u32.to_le_bytes());
        v.extend_from_slice(&(data.len() as u32).to_le_bytes());
    }
    v.extend_from_slice(b"data");
    v.extend_from_slice(&(data.len() as u32).to_le_bytes());
    v.extend_from_slice(data);
    v
}

/// Sun .au, µ-law (encoding 1), big-endian header.
fn au(rate: u32, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(24 + data.len());
    v.extend_from_slice(b".snd");
    for w in [24u32, data.len() as u32, 1, rate, 1] {
        v.extend_from_slice(&w.to_be_bytes());
    }
    v.extend_from_slice(data);
    v
}

fn ulaw(pcm: i16) -> u8 {
    const BIAS: i32 = 0x84;
    const CLIP: i32 = 32635;
    let mut s = pcm as i32;
    let sign = if s < 0 {
        s = -s;
        0x80
    } else {
        0
    };
    s = s.min(CLIP) + BIAS;
    let top = (s >> 7) & 0xff;
    let exponent = if top == 0 { 0 } else { 31 - (top as u32).leading_zeros() as i32 };
    let mantissa = (s >> (exponent + 3)) & 0x0f;
    !(sign | (exponent << 4) | mantissa) as u8
}

fn alaw(pcm: i16) -> u8 {
    const SEG_END: [i32; 8] = [0x1f, 0x3f, 0x7f, 0xff, 0x1ff, 0x3ff, 0x7ff, 0xfff];
    let mut v = (pcm as i32) >> 3;
    let mask = if v >= 0 {
        0xd5
    } else {
        v = -v - 1;
        0x55
    };
    let seg = SEG_END.iter().position(|&e| v <= e).unwrap_or(8) as i32;
    if seg >= 8 {
        return (0x7f ^ mask) as u8;
    }
    let mant = if seg < 2 { (v >> 1) & 0x0f } else { (v >> seg) & 0x0f };
    ((seg << 4 | mant) ^ mask) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values from the G.711 tables: silence, the extremes, and a mid code.
    #[test]
    fn g711_matches_the_reference() {
        assert_eq!(ulaw(0), 0xff);
        assert_eq!(ulaw(-1), 0x7f);
        assert_eq!(ulaw(32767), 0x80);
        assert_eq!(ulaw(-32768), 0x00);
        assert_eq!(ulaw(1000), 0xce);
        assert_eq!(alaw(0), 0xd5);
        assert_eq!(alaw(-8), 0x55);
        assert_eq!(alaw(32767), 0xaa);
        assert_eq!(alaw(-32768), 0x2a);
        assert_eq!(alaw(1000), 0xfa);
    }

    #[test]
    fn companded_wav_has_fmt_and_fact() {
        let w = encode("mulaw-wav", &[0u8; 20], 8000).unwrap();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize, w.len() - 8);
        assert_eq!(&w[12..16], b"fmt ");
        assert_eq!(u16::from_le_bytes([w[20], w[21]]), 7);
        assert_eq!(&w[38..42], b"fact");
        assert_eq!(&w[50..54], b"data");
        assert_eq!(w.len(), 58 + 10);
    }
}
