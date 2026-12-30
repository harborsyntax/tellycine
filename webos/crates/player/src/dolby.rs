//! Makes Dolby Digital of samples, as the TV's decoder won't start with them as they are.

use crate::sound::lasting;
use std::task::{Context, Poll, Waker};
use zvidlib_ac3_encoder::ac3_audio_encoder_factory;
use zvidlib_core::{
    AudioBuffer, AudioEncoder, AudioEncoderConfig, AudioEncoderFactory, Codec, CodecProfile, FrameIndex,
    HardwarePreference, Limits, SampleRange,
};

/// Enough bits a second that nothing's lost to the ear.
const BITS: u32 = 448_000;
/// The rates that Dolby Digital has.
const RATES: [u32; 3] = [32_000, 44_100, 48_000];
/// How many samples of silence the encoder puts first.
const SILENCE: usize = 256;
/// How far, in nanoseconds, the stream's times can be from the count of samples before starting again.
const APART: i64 = 40_000_000;

pub struct Dolby {
    rate: u32,
    /// How many times to give each sample, for a rate that's lower than Dolby Digital has.
    times: usize,
    encoder: Box<dyn AudioEncoder>,
    /// The time of the first sample the encoder was given, and how many it's had.
    start: i64,
    count: usize,
}

impl Dolby {
    /// `None` for a rate it can't be made of.
    pub fn new(rate: u32) -> Option<Dolby> {
        let times = [1, 2, 4].into_iter().find(|times| RATES.contains(&(rate * times)))?;
        let rate = rate * times;
        Some(Dolby { rate, times: times as usize, encoder: encoder(rate)?, start: 0, count: 0 })
    }

    /// Takes the samples for a time, with one channel or two, and gives the frames that are ready with
    /// the time each is for.
    pub fn take(&mut self, time: i64, samples: &[i16], channels: usize) -> Vec<(i64, Vec<u8>)> {
        if self.count == 0 || (time - self.start - lasting(self.count, self.rate)).abs() > APART {
            if self.count > 0 {
                let Some(encoder) = encoder(self.rate) else { return Vec::new() };
                self.encoder = encoder;
            }
            (self.start, self.count) = (time, 0);
        }
        let pairs = samples.chunks_exact(channels).map(|s| [s[0], s[channels - 1]].map(|s| f32::from(s) / 32768.0));
        let samples: Vec<f32> = pairs.flat_map(|pair| std::iter::repeat_n(pair, self.times)).flatten().collect();
        let (first, last) = (self.count, self.count + samples.len() / 2);
        self.count = last;
        let range = SampleRange { start: first as u64, end: last as u64 };
        let samples = AudioBuffer { range, sample_rate: self.rate, channels: 2, samples };
        let mut encoding = self.encoder.encode(FrameIndex(first as u64), samples);
        // It's only asynchronous for encoders that are hardware. This one's done at once.
        let Poll::Ready(Ok(frames)) = encoding.as_mut().poll(&mut Context::from_waker(Waker::noop())) else {
            return Vec::new();
        };
        let start = self.start - lasting(SILENCE, self.rate);
        frames.into_iter().map(|frame| (start + lasting(frame.dts as usize, self.rate), frame.data)).collect()
    }
}

fn encoder(rate: u32) -> Option<Box<dyn AudioEncoder>> {
    let about = AudioEncoderConfig {
        codec: Codec::Ac3,
        profile: CodecProfile::Ac3,
        sample_rate: rate,
        channels: 2,
        timescale: rate,
        configuration: BITS.to_be_bytes().to_vec(),
    };
    ac3_audio_encoder_factory(HardwarePreference::Avoid).create(&about, &Limits::default()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use stream::audio::{Sound, describe};

    #[test]
    fn any_rate_and_channels_become_dolby_stereo() {
        for (rate, becomes, channels) in
            [(48_000, 48_000, 2), (44_100, 44_100, 1), (24_000, 48_000, 2), (11_025, 44_100, 1)]
        {
            let mut dolby = Dolby::new(rate).unwrap();
            // A second and a bit.
            let samples = vec![100; (rate as usize + 5000) * channels];
            let made = dolby.take(0, &samples, channels);
            let lasts = lasting(1536, becomes);
            assert!(made.len() as i64 * lasts > 1_000_000_000, "{} of {rate}", made.len());
            for (time, frame) in &made {
                assert_eq!(
                    describe(stream::ts::Codec::Ac3, frame),
                    Some(Sound { channels: 2, rate: becomes }),
                    "{time}"
                );
            }
        }
        assert!(Dolby::new(96_000).is_none());
    }

    #[test]
    fn it_keeps_to_the_streams_times() {
        let mut dolby = Dolby::new(48_000).unwrap();
        let mut give = |time: i64| {
            let made = dolby.take(time * 1_000_000, &[0; 4800 * 2], 2);
            made.iter().map(|(time, _)| time / 1_000_000).collect::<Vec<_>>()
        };
        // A tenth of a second each time, the first and second with nothing between them.
        assert_eq!((give(1000), give(1100)), (vec![994, 1026, 1058], vec![1090, 1122, 1154]));
        // A few milliseconds out is nothing. A second is a gap.
        assert_eq!((give(1205), give(2300)), (vec![1186, 1218, 1250], vec![2294, 2326, 2358]));
    }
}
