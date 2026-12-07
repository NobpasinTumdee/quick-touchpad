//! แปลงเสียง (pure — มีเทสต์): downmix หลายช่อง → stereo, f32 → i16
//!
//! ช่องเสียงใน buffer ของ WASAPI เรียงตามบิตที่ตั้งใน channel mask (บิตต่ำก่อน)

/// ตำแหน่งลำโพงใน `dwChannelMask` (WAVEFORMATEXTENSIBLE)
pub mod speaker {
    pub const FRONT_LEFT: u32 = 0x1;
    pub const FRONT_RIGHT: u32 = 0x2;
    pub const FRONT_CENTER: u32 = 0x4;
    pub const LOW_FREQUENCY: u32 = 0x8;
    pub const BACK_LEFT: u32 = 0x10;
    pub const BACK_RIGHT: u32 = 0x20;
    pub const FRONT_LEFT_OF_CENTER: u32 = 0x40;
    pub const FRONT_RIGHT_OF_CENTER: u32 = 0x80;
    pub const BACK_CENTER: u32 = 0x100;
    pub const SIDE_LEFT: u32 = 0x200;
    pub const SIDE_RIGHT: u32 = 0x400;
    pub const TOP_CENTER: u32 = 0x800;
    pub const TOP_FRONT_LEFT: u32 = 0x1000;
    pub const TOP_FRONT_CENTER: u32 = 0x2000;
    pub const TOP_FRONT_RIGHT: u32 = 0x4000;
    pub const TOP_BACK_LEFT: u32 = 0x8000;
    pub const TOP_BACK_CENTER: u32 = 0x10000;
    pub const TOP_BACK_RIGHT: u32 = 0x20000;
}

use speaker::*;

/// -3 dB
const MINUS_3DB: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// channel mask มาตรฐานเมื่ออุปกรณ์ไม่ได้บอกมา (หรือบอกไม่ครบ)
pub fn default_mask(channels: usize) -> u32 {
    match channels {
        1 => FRONT_CENTER,
        2 => FRONT_LEFT | FRONT_RIGHT,
        3 => FRONT_LEFT | FRONT_RIGHT | FRONT_CENTER,
        4 => FRONT_LEFT | FRONT_RIGHT | BACK_LEFT | BACK_RIGHT,
        5 => FRONT_LEFT | FRONT_RIGHT | FRONT_CENTER | BACK_LEFT | BACK_RIGHT,
        6 => FRONT_LEFT | FRONT_RIGHT | FRONT_CENTER | LOW_FREQUENCY | BACK_LEFT | BACK_RIGHT,
        8 => {
            FRONT_LEFT
                | FRONT_RIGHT
                | FRONT_CENTER
                | LOW_FREQUENCY
                | BACK_LEFT
                | BACK_RIGHT
                | SIDE_LEFT
                | SIDE_RIGHT
        }
        _ => 0,
    }
}

/// ค่าคูณ (ซ้าย, ขวา) ของลำโพงหนึ่งตำแหน่ง
fn coefficient(position: Option<u32>) -> (f32, f32) {
    match position {
        Some(FRONT_LEFT | FRONT_LEFT_OF_CENTER) => (1.0, 0.0),
        Some(FRONT_RIGHT | FRONT_RIGHT_OF_CENTER) => (0.0, 1.0),
        Some(FRONT_CENTER | BACK_CENTER | TOP_CENTER | TOP_FRONT_CENTER | TOP_BACK_CENTER) => {
            (MINUS_3DB, MINUS_3DB)
        }
        // ซับวูฟเฟอร์: ทิ้ง (ลำโพงมือถือเล่นไม่ได้อยู่แล้ว และทำให้เสียงอื่นเบาลงโดยไม่จำเป็น)
        Some(LOW_FREQUENCY) => (0.0, 0.0),
        Some(BACK_LEFT | SIDE_LEFT | TOP_FRONT_LEFT | TOP_BACK_LEFT) => (MINUS_3DB, 0.0),
        Some(BACK_RIGHT | SIDE_RIGHT | TOP_FRONT_RIGHT | TOP_BACK_RIGHT) => (0.0, MINUS_3DB),
        // ไม่รู้ตำแหน่ง: ใส่ทั้งสองข้างเบาๆ
        _ => (0.5, 0.5),
    }
}

/// ตาราง downmix ของแต่ละช่องอินพุต → (ซ้าย, ขวา)
///
/// - mono → copy ลงทั้ง 2 ช่อง
/// - stereo → ผ่านตรง
/// - หลายช่อง → ITU-style (-3 dB สำหรับ center/surround, ทิ้ง LFE) แล้ว normalize ไม่ให้ clip
pub fn downmix_matrix(channels: usize, mask: u32) -> Vec<(f32, f32)> {
    if channels == 0 {
        return Vec::new();
    }
    if channels == 1 {
        return vec![(1.0, 1.0)];
    }
    // ใช้ mask ของอุปกรณ์ถ้ามีบิตพอ ไม่งั้นใช้ค่ามาตรฐาน
    let mask = if (mask.count_ones() as usize) >= channels {
        mask
    } else {
        default_mask(channels)
    };
    let mut positions = (0..32).map(|b| 1u32 << b).filter(|bit| mask & bit != 0);
    let mut m: Vec<(f32, f32)> = (0..channels)
        .map(|_| coefficient(positions.next()))
        .collect();
    let sum_l: f32 = m.iter().map(|c| c.0).sum();
    let sum_r: f32 = m.iter().map(|c| c.1).sum();
    let peak = sum_l.max(sum_r);
    if peak > 1.0 {
        for c in &mut m {
            c.0 /= peak;
            c.1 /= peak;
        }
    }
    m
}

/// f32 (-1..1) → i16 พร้อม clamp (NaN → 0)
pub fn f32_to_i16(x: f32) -> i16 {
    if x.is_nan() {
        return 0;
    }
    (x.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// แปลง f32 interleaved หลายช่อง → i16 stereo interleaved (ต่อท้าย `out`)
pub fn to_stereo_i16(input: &[f32], matrix: &[(f32, f32)], out: &mut Vec<i16>) {
    let channels = matrix.len();
    if channels == 0 {
        return;
    }
    out.reserve(input.len() / channels * 2);
    for frame in input.chunks_exact(channels) {
        let (mut l, mut r) = (0.0f32, 0.0f32);
        for (s, (cl, cr)) in frame.iter().zip(matrix) {
            l += s * cl;
            r += s * cr;
        }
        out.push(f32_to_i16(l));
        out.push(f32_to_i16(r));
    }
}

/// bytes little-endian f32 → f32 (ใช้กับ buffer ดิบจาก WASAPI)
pub fn f32_from_le_bytes(bytes: &[u8], out: &mut Vec<f32>) {
    out.clear();
    out.extend(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f32_to_i16_clamps() {
        assert_eq!(f32_to_i16(0.0), 0);
        assert_eq!(f32_to_i16(1.0), 32767);
        assert_eq!(f32_to_i16(-1.0), -32767);
        assert_eq!(f32_to_i16(2.5), 32767);
        assert_eq!(f32_to_i16(-7.0), -32767);
        assert_eq!(f32_to_i16(0.5), 16384);
        assert_eq!(f32_to_i16(f32::NAN), 0);
        assert_eq!(f32_to_i16(f32::INFINITY), 32767);
    }

    #[test]
    fn mono_is_copied_to_both_channels() {
        let m = downmix_matrix(1, 0);
        let mut out = Vec::new();
        to_stereo_i16(&[0.5, -0.25], &m, &mut out);
        assert_eq!(out, [16384, 16384, -8192, -8192]);
    }

    #[test]
    fn stereo_passes_through() {
        let m = downmix_matrix(2, FRONT_LEFT | FRONT_RIGHT);
        assert_eq!(m, [(1.0, 0.0), (0.0, 1.0)]);
        let mut out = Vec::new();
        to_stereo_i16(&[1.0, -1.0, 0.25, 0.0], &m, &mut out);
        assert_eq!(out, [32767, -32767, 8192, 0]);
        // mask 0 → ใช้ค่ามาตรฐาน
        assert_eq!(downmix_matrix(2, 0), m);
    }

    #[test]
    fn five_one_downmix() {
        let m = downmix_matrix(6, default_mask(6));
        // FL FR FC LFE BL BR
        let peak = 1.0 + 2.0 * MINUS_3DB;
        let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
        assert!(close(m[0].0, 1.0 / peak) && m[0].1 == 0.0, "FL → L");
        assert!(m[1].0 == 0.0 && close(m[1].1, 1.0 / peak), "FR → R");
        assert!(close(m[2].0, MINUS_3DB / peak) && close(m[2].1, MINUS_3DB / peak));
        assert_eq!(m[3], (0.0, 0.0), "LFE ถูกทิ้ง");
        assert!(close(m[4].0, MINUS_3DB / peak) && m[4].1 == 0.0, "BL → L");
        assert!(m[5].0 == 0.0 && close(m[5].1, MINUS_3DB / peak), "BR → R");
        // ทุกช่องเต็ม → ไม่ clip (ผลรวมแต่ละข้าง = 1.0)
        let mut out = Vec::new();
        to_stereo_i16(&[1.0; 6], &m, &mut out);
        assert_eq!(out, [32767, 32767]);
        // เสียงเฉพาะซ้ายหน้า → ออกซ้ายอย่างเดียว
        out.clear();
        to_stereo_i16(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0], &m, &mut out);
        assert!(out[0] > 0 && out[1] == 0);
    }

    #[test]
    fn seven_one_downmix_is_balanced_and_bounded() {
        let m = downmix_matrix(8, default_mask(8));
        assert_eq!(m.len(), 8);
        let sum_l: f32 = m.iter().map(|c| c.0).sum();
        let sum_r: f32 = m.iter().map(|c| c.1).sum();
        assert!((sum_l - 1.0).abs() < 1e-5 && (sum_r - 1.0).abs() < 1e-5);
        assert_eq!(m[3], (0.0, 0.0));
        // SL (ช่อง 6) → ซ้าย, SR (ช่อง 7) → ขวา
        assert!(m[6].0 > 0.0 && m[6].1 == 0.0);
        assert!(m[7].0 == 0.0 && m[7].1 > 0.0);
    }

    #[test]
    fn mask_with_too_few_bits_uses_default() {
        // อุปกรณ์บอก mask แค่ 2 บิตแต่มี 6 ช่อง
        assert_eq!(
            downmix_matrix(6, FRONT_LEFT | FRONT_RIGHT),
            downmix_matrix(6, default_mask(6))
        );
        // จำนวนช่องแปลกๆ → ไม่ panic
        let m = downmix_matrix(12, 0);
        assert_eq!(m.len(), 12);
        let mut out = Vec::new();
        to_stereo_i16(&[0.1; 24], &m, &mut out);
        assert_eq!(out.len(), 4);
    }

    #[test]
    fn partial_frames_are_ignored() {
        let m = downmix_matrix(2, 0);
        let mut out = Vec::new();
        to_stereo_i16(&[0.1, 0.2, 0.3], &m, &mut out);
        assert_eq!(out.len(), 2);
        to_stereo_i16(&[0.1], &[], &mut out);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn reads_le_f32() {
        let mut v = Vec::new();
        let bytes: Vec<u8> = [0.5f32, -1.0]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        f32_from_le_bytes(&bytes, &mut v);
        assert_eq!(v, [0.5, -1.0]);
    }
}
