//! WASAPI loopback — จับเสียงที่ default render device กำลังเล่น (shared mode)
//!
//! - ใช้ mix format ของอุปกรณ์ (ปกติ f32) ไม่ resample (เบราว์เซอร์ resample ให้เอง)
//!   ถ้า mix format ไม่ใช่ f32 → ขอ f32 ที่ rate/ช่องเดิมด้วย autoconvert
//! - downmix → stereo i16 เอง ([`super::convert`])
//! - polling ทุก 10 ms (loopback แบบ event ไม่เสถียรบน Windows บางรุ่น)
//! - เช็ก default device ทุก [`AUDIO_DEVICE_POLL`] — เปลี่ยน → คืน `Ok` ให้ hub เปิดใหม่ทันที
//! - device invalidated / error อื่น → คืน `Err` ให้ hub retry แบบ backoff

use super::convert::{downmix_matrix, f32_from_le_bytes, to_stereo_i16};
use super::{AudioSink, AudioSource, CaptureCtl};
use crate::config::AUDIO_DEVICE_POLL;
use std::time::{Duration, Instant};
use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

/// polling interval ของการอ่าน buffer
const POLL: Duration = Duration::from_millis(10);
/// ขนาด buffer ของ WASAPI (100-ns) — 200 ms เผื่อ thread ถูกหน่วง
const BUFFER_HNS: i64 = 2_000_000;
/// ไม่มี packet นานเท่านี้ → ถือว่าเสียงขาดช่วง (ทิ้งเศษ frame)
const GAP_AFTER: Duration = Duration::from_millis(60);

/// แหล่งเสียงจริงบน Windows
pub struct WasapiLoopback;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// COM ของ thread นี้ (MTA) — uninit เมื่อ drop ถ้าเราเป็นคน init
struct Com(bool);

impl Com {
    fn init() -> Self {
        Self(wasapi::initialize_mta().is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: init สำเร็จบน thread นี้ และ object ของ COM ทั้งหมดถูก drop ก่อน `Com` (ประกาศก่อนสุด)
            unsafe { wasapi::deinitialize() };
        }
    }
}

impl AudioSource for WasapiLoopback {
    fn capture(&self, ctl: &CaptureCtl, sink: &mut dyn AudioSink) -> Result<(), String> {
        let _com = Com::init();
        let enumerator = DeviceEnumerator::new().map_err(err)?;
        let device = enumerator
            .get_default_device(Direction::Render)
            .map_err(err)?;
        let device_id = device.get_id().map_err(err)?;
        let mut client = device.get_iaudioclient().map_err(err)?;
        let mix = client.get_mixformat().map_err(err)?;
        let rate = mix.get_samplespersec();
        let channels = mix.get_nchannels() as usize;
        let is_f32 =
            matches!(mix.get_subformat(), Ok(SampleType::Float)) && mix.get_bitspersample() == 32;
        let (format, autoconvert) = if is_f32 {
            (mix.clone(), false)
        } else {
            let mask = mix.get_dwchannelmask();
            let f = WaveFormat::new(
                32,
                32,
                SampleType::Float,
                rate as usize,
                channels,
                Some(mask),
            );
            (f, true)
        };
        let matrix = downmix_matrix(channels, format.get_dwchannelmask());
        let block_align = format.get_blockalign() as usize;
        client
            .initialize_client(
                &format,
                Direction::Capture,
                StreamMode::PollingShared {
                    autoconvert,
                    buffer_duration_hns: BUFFER_HNS,
                },
                None,
            )
            .map_err(err)?;
        let capture = client.get_audiocaptureclient().map_err(err)?;
        client.start_stream().map_err(err)?;
        sink.format(rate);

        let mut raw: Vec<u8> = Vec::new();
        let mut floats: Vec<f32> = Vec::new();
        let mut stereo: Vec<i16> = Vec::new();
        let mut last_data = Instant::now();
        let mut in_gap = false;
        let mut last_device_check = Instant::now();
        let result = loop {
            if ctl.should_stop() {
                break Ok(());
            }
            std::thread::sleep(POLL);
            loop {
                let frames = match capture.get_next_packet_size() {
                    Ok(Some(n)) => n as usize,
                    Ok(None) => 0,
                    Err(e) => return Err(err(e)),
                };
                if frames == 0 {
                    break;
                }
                raw.resize(frames * block_align, 0);
                let (read, info) = capture.read_from_device(&mut raw).map_err(err)?;
                if info.flags.silent {
                    // ไม่มีเสียงเล่น: ห้ามส่ง frame เงียบ
                    if !in_gap {
                        sink.gap();
                        in_gap = true;
                    }
                    continue;
                }
                if info.flags.data_discontinuity {
                    sink.gap();
                }
                in_gap = false;
                last_data = Instant::now();
                f32_from_le_bytes(&raw[..read as usize * block_align], &mut floats);
                stereo.clear();
                to_stereo_i16(&floats, &matrix, &mut stereo);
                sink.samples(&stereo);
            }
            if !in_gap && last_data.elapsed() >= GAP_AFTER {
                // loopback หยุดส่ง packet เมื่อไม่มีอะไรเล่น
                sink.gap();
                in_gap = true;
            }
            if last_device_check.elapsed() >= AUDIO_DEVICE_POLL {
                last_device_check = Instant::now();
                match enumerator
                    .get_default_device(Direction::Render)
                    .and_then(|d| d.get_id())
                {
                    Ok(id) if id != device_id => break Ok(()), // อุปกรณ์หลักเปลี่ยน → เปิดใหม่
                    Ok(_) => {}
                    Err(e) => break Err(err(e)),
                }
            }
        };
        let _ = client.stop_stream();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Count {
        rate: u32,
        samples: usize,
    }
    impl AudioSink for Count {
        fn format(&mut self, sample_rate: u32) {
            self.rate = sample_rate;
        }
        fn samples(&mut self, stereo: &[i16]) {
            self.samples += stereo.len() / 2;
        }
        fn gap(&mut self) {}
    }

    /// เปิด loopback ของอุปกรณ์จริง 1 วินาที (ต้องมีอุปกรณ์เสียง) — `cargo test -- --ignored wasapi`
    #[test]
    #[ignore]
    fn wasapi_loopback_opens_real_device() {
        let started = Instant::now();
        let stop = || started.elapsed() >= Duration::from_secs(1);
        let mut sink = Count {
            rate: 0,
            samples: 0,
        };
        WasapiLoopback
            .capture(&CaptureCtl::new(&stop), &mut sink)
            .unwrap();
        assert!(sink.rate >= 8000, "rate {}", sink.rate);
        eprintln!("rate {} Hz, {} samples in 1 s", sink.rate, sink.samples);
    }
}
