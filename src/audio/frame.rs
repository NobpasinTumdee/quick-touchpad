//! ตัดเสียง stereo i16 เป็น frame ละ 20 ms แล้วเข้ารหัสเป็นข้อความ binary ของ `/audio`
//!
//! รูปแบบ: `[seq:u32 LE][pcm s16le interleaved L R L R …]`

use crate::config::AUDIO_FRAME_MS;
use bytes::{BufMut, Bytes, BytesMut};

/// จำนวน sample ต่อช่องใน 1 frame
pub fn frame_samples(sample_rate: u32) -> usize {
    (sample_rate as usize * AUDIO_FRAME_MS as usize / 1000).max(1)
}

/// เข้ารหัส frame หนึ่ง (pcm = stereo interleaved)
pub fn encode(seq: u32, pcm: &[i16]) -> Bytes {
    let mut b = BytesMut::with_capacity(4 + pcm.len() * 2);
    b.put_u32_le(seq);
    for s in pcm {
        b.put_i16_le(*s);
    }
    b.freeze()
}

/// สะสม sample จนครบ frame (ไม่ส่ง frame ที่ไม่เต็ม)
pub struct Framer {
    /// sample ต่อ frame ทั้งสองช่องรวมกัน
    frame_len: usize,
    buf: Vec<i16>,
    seq: u32,
}

impl Framer {
    pub fn new(sample_rate: u32) -> Self {
        let frame_len = frame_samples(sample_rate) * 2;
        Self {
            frame_len,
            buf: Vec::with_capacity(frame_len),
            seq: 0,
        }
    }

    /// เติม sample (stereo interleaved) — เรียก `emit` ทุกครั้งที่ครบหนึ่ง frame
    pub fn push(&mut self, stereo: &[i16], mut emit: impl FnMut(Bytes)) {
        let mut rest = stereo;
        while !rest.is_empty() {
            let take = (self.frame_len - self.buf.len()).min(rest.len());
            self.buf.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if self.buf.len() == self.frame_len {
                emit(encode(self.seq, &self.buf));
                self.seq = self.seq.wrapping_add(1);
                self.buf.clear();
            }
        }
    }

    /// เสียงขาดช่วง (ไม่มีเสียงเล่น / discontinuity) → ทิ้งเศษที่ค้าง ไม่ส่ง frame เงียบ
    pub fn reset(&mut self) {
        self.buf.clear();
    }

    /// มีเศษ sample ค้างอยู่ไหม
    pub fn has_partial(&self) -> bool {
        !self.buf.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_sizes() {
        assert_eq!(frame_samples(48_000), 960);
        assert_eq!(frame_samples(44_100), 882);
        assert_eq!(frame_samples(96_000), 1920);
        assert_eq!(frame_samples(0), 1);
    }

    #[test]
    fn encodes_header_and_pcm() {
        let b = encode(0x0102_0304, &[1, -2]);
        assert_eq!(&b[..], &[0x04, 0x03, 0x02, 0x01, 0x01, 0x00, 0xFE, 0xFF]);
    }

    #[test]
    fn framer_emits_full_frames_with_increasing_seq() {
        let mut f = Framer::new(48_000);
        let mut frames = Vec::new();
        // 2.5 frame แบ่งส่งเป็นก้อนขนาดไม่ลงตัว
        let samples: Vec<i16> = (0..960 * 2 * 5 / 2).map(|i| i as i16).collect();
        for chunk in samples.chunks(333) {
            f.push(chunk, |b| frames.push(b));
        }
        assert_eq!(frames.len(), 2);
        assert!(f.has_partial());
        for (i, fr) in frames.iter().enumerate() {
            assert_eq!(fr.len(), 4 + 960 * 2 * 2);
            assert_eq!(u32::from_le_bytes(fr[..4].try_into().unwrap()), i as u32);
        }
        // sample แรกของ frame ที่สองต่อจาก frame แรกพอดี
        assert_eq!(i16::from_le_bytes([frames[1][4], frames[1][5]]), 1920);
        // reset ทิ้งเศษ — frame ต่อไปเริ่มจากข้อมูลใหม่ แต่ seq นับต่อ
        f.reset();
        assert!(!f.has_partial());
        f.push(&vec![7i16; 1920], |b| frames.push(b));
        assert_eq!(frames.len(), 3);
        assert_eq!(u32::from_le_bytes(frames[2][..4].try_into().unwrap()), 2);
        assert_eq!(i16::from_le_bytes([frames[2][4], frames[2][5]]), 7);
    }
}
