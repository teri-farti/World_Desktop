//! One codec state per direction. PCM is interleaved in WAVEFORMATEXTENSIBLE order.
use libopus_sys::*;
use std::io;
use wd_protocol::AudioProfile;

fn layout(p: &AudioProfile) -> io::Result<(i32, i32, &'static [u8])> {
    p.validate()?;
    Ok(match p.channels {
        1 => (1, 0, &[0]),
        2 => (1, 1, &[0, 1]),
        6 => (4, 2, &[0, 1, 4, 5, 2, 3]),
        8 => (5, 3, &[0, 1, 6, 7, 2, 3, 4, 5]),
        _ => unreachable!(),
    })
}
fn check(n: i32) -> io::Result<usize> {
    usize::try_from(n).map_err(|_| io::Error::other(format!("Opus error {n}")))
}

pub struct Encoder(*mut OpusMSEncoder, usize, usize);
impl Encoder {
    pub fn new(p: &AudioProfile) -> io::Result<Self> {
        let (streams, coupled, map) = layout(p)?;
        let voice = p.channels == 1;
        let mode = if voice {
            OPUS_APPLICATION_VOIP
        } else {
            OPUS_APPLICATION_RESTRICTED_LOWDELAY
        };
        let mut err = 0;
        // SAFETY: layout supplies one valid mapping byte per input channel.
        unsafe {
            let ptr = opus_multistream_encoder_create(
                48000,
                p.channels.into(),
                streams,
                coupled,
                map.as_ptr(),
                mode as i32,
                &mut err,
            );
            check(err)?;
            if ptr.is_null() {
                return Err(io::ErrorKind::OutOfMemory.into());
            }
            let encoder = Self(ptr, p.samples(), map.len());
            for (ctl, n) in [
                (OPUS_SET_BITRATE_REQUEST, p.opus_kbps as i32 * 1000),
                (
                    OPUS_SET_SIGNAL_REQUEST,
                    if voice {
                        OPUS_SIGNAL_VOICE
                    } else {
                        OPUS_SIGNAL_MUSIC
                    } as i32,
                ),
                (
                    OPUS_SET_PACKET_LOSS_PERC_REQUEST,
                    if voice { 15 } else { 0 },
                ),
                (
                    OPUS_SET_INBAND_FEC_REQUEST,
                    i32::from(voice && p.frame_us == 10000),
                ),
            ] {
                check(opus_multistream_encoder_ctl(ptr, ctl as i32, n))?;
            }
            Ok(encoder)
        }
    }
    pub fn encode(&mut self, pcm: &[f32]) -> io::Result<Vec<u8>> {
        if pcm.len() != self.1 * self.2 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        // Room for timestamp, epoch, sequence and authentication in one QUIC datagram.
        let mut out = vec![0; 1080];
        let n = unsafe {
            opus_multistream_encode_float(
                self.0,
                pcm.as_ptr(),
                self.1 as i32,
                out.as_mut_ptr(),
                out.len() as i32,
            )
        };
        out.truncate(check(n)?);
        Ok(out)
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe { opus_multistream_encoder_destroy(self.0) }
    }
}
pub struct Decoder(*mut OpusMSDecoder, usize, usize);
impl Decoder {
    pub fn new(p: &AudioProfile) -> io::Result<Self> {
        let (streams, coupled, map) = layout(p)?;
        let mut err = 0;
        let ptr = unsafe {
            opus_multistream_decoder_create(
                48000,
                p.channels.into(),
                streams,
                coupled,
                map.as_ptr(),
                &mut err,
            )
        };
        check(err)?;
        if ptr.is_null() {
            return Err(io::ErrorKind::OutOfMemory.into());
        }
        Ok(Self(ptr, p.samples(), map.len()))
    }
    pub fn decode(&mut self, packet: &[u8], fec: bool, out: &mut [f32]) -> io::Result<()> {
        if out.len() != self.1 * self.2 || packet.len() > 1080 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let ptr = if packet.is_empty() {
            std::ptr::null()
        } else {
            packet.as_ptr()
        };
        // A null input invokes native PLC. A FEC decode leaves the following
        // packet in the queue for its normal decode on the next deadline.
        let n = unsafe {
            opus_multistream_decode_float(
                self.0,
                ptr,
                packet.len() as i32,
                out.as_mut_ptr(),
                self.1 as i32,
                fec.into(),
            )
        };
        if check(n)? != self.1 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { opus_multistream_decoder_destroy(self.0) }
    }
}
pub fn self_test() -> io::Result<()> {
    for channels in [1, 2, 6, 8] {
        for frame_us in [2500, 5000, 10000] {
            let p = AudioProfile {
                frame_us,
                channels,
                ..Default::default()
            };
            let mut enc = Encoder::new(&p)?;
            let mut dec = Decoder::new(&p)?;
            let mut pcm = vec![0.0; p.samples() * channels as usize];
            for i in 0..5 {
                for (j, s) in pcm.iter_mut().enumerate() {
                    *s = ((j + i) as f32 * 0.02).sin() * 0.1;
                }
                let bytes = enc.encode(&pcm)?;
                dec.decode(&bytes, false, &mut pcm)?;
            }
            if !pcm.iter().any(|x| x.abs() > 1e-5) || pcm.iter().any(|x| !x.is_finite()) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            dec.decode(&[], false, &mut pcm)?;
        }
    }
    Ok(())
}
#[test]
fn round_trips_and_conceals_loss() {
    self_test().unwrap()
}
