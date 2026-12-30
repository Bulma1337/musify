//! One output pipeline at a fixed sample rate: output stream + mixer thread + analyzer thread.
//! Rebuilt whenever the device, the output mode or (in exclusive mode) the rate changes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::Sender;

use super::OutputFactory;
use super::mixer::{Meters, Mixer, MixerEvent, MixerMsg};
use crate::ENGINE_CHANNELS;
use crate::analysis::SpectrumAnalyzer;
use crate::api::{DspConfig, OutputConfig, OutputFormat, SpectrumFrame};
use crate::dsp::DspChain;
use crate::output::{OutputError, OutputEvent, OutputRequest, OutputStream, SourceSpec};

/// Output ring size and how full the mixer keeps it.
const OUTPUT_RING_MS: f64 = 200.0;
const OUTPUT_TARGET_FILL_MS: f64 = 50.0;
/// Device buffer requested in exclusive mode.
const EXCLUSIVE_BUFFER_MS: u32 = 20;
const SPECTRUM_BANDS: usize = 96;
const SPECTRUM_INTERVAL: Duration = Duration::from_millis(33);

pub(crate) struct PipelineSettings<'a> {
    pub output: &'a OutputConfig,
    /// Exclusive mode: the track to open the device for (`None` = at the shared-mode rate).
    pub exclusive_source: Option<SourceSpec>,
    pub dsp: &'a DspConfig,
    pub volume_gain: f64,
    pub crossfade_frames_ms: u32,
    pub skip_same_album: bool,
}

pub(crate) struct Pipeline {
    pub rate: u32,
    pub format: OutputFormat,
    pub mixer: Sender<MixerMsg>,
    pub meters: Arc<Meters>,
    output: Box<dyn OutputStream>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Pipeline {
    pub fn build(
        factory: &mut dyn OutputFactory,
        settings: PipelineSettings<'_>,
        mixer_events: Sender<MixerEvent>,
        output_events: Sender<OutputEvent>,
        spectrum: Sender<SpectrumFrame>,
    ) -> Result<Self, OutputError> {
        let shared_rate = factory.sample_rate(settings.output)?;
        let requested = settings.output.exclusive.then(|| {
            settings.exclusive_source.unwrap_or(SourceSpec {
                sample_rate: shared_rate,
                bits: None,
                float: false,
            })
        });
        let ring_rate = requested.map_or(shared_rate, |s| s.sample_rate.max(shared_rate));

        // f64 all the way to the device callback: see `output/mod.rs` (32-bit sources).
        let ring_samples =
            ((f64::from(ring_rate) * OUTPUT_RING_MS / 1000.0) as usize).max(4096) * ENGINE_CHANNELS;
        let (out_tx, out_rx) = rtrb::RingBuffer::<f64>::new(ring_samples);
        let request = OutputRequest {
            exclusive_source: requested,
            buffer_ms: EXCLUSIVE_BUFFER_MS,
        };
        let output = factory.open(settings.output, request, out_rx, output_events)?;
        let format = output.format().clone();
        let control = output.control();
        // The stream decides the final rate (exclusive negotiates; it may also have fallen back
        // to shared mode).
        let rate = format.sample_rate;

        let mut chain = DspChain::new(rate);
        chain.set_config(settings.dsp);
        chain.set_volume(settings.volume_gain);
        // Start settled: gliding from the chain's defaults would play the first milliseconds at
        // full volume.
        chain.reset();

        let (mixer_tx, mixer_rx) = crossbeam_channel::unbounded();
        let (tap_tx, tap_rx) = rtrb::RingBuffer::<f32>::new(rate as usize / 2);
        let meters = Meters::new();
        let stop = Arc::new(AtomicBool::new(false));

        let mixer = Mixer::new(
            rate,
            chain,
            out_tx,
            tap_tx,
            meters.clone(),
            mixer_rx,
            mixer_events,
            OUTPUT_TARGET_FILL_MS,
            control,
        );
        let crossfade_frames = u64::from(settings.crossfade_frames_ms) * u64::from(rate) / 1000;
        let _ = mixer_tx.send(MixerMsg::Crossfade {
            frames: crossfade_frames,
            skip_same_album: settings.skip_same_album,
        });

        let mut threads = Vec::new();
        {
            let stop = stop.clone();
            threads.push(
                std::thread::Builder::new()
                    .name("musify-mixer".into())
                    .spawn(move || mixer.run(stop))
                    .expect("spawn mixer thread"),
            );
        }
        {
            let stop = stop.clone();
            let meters = meters.clone();
            threads.push(
                std::thread::Builder::new()
                    .name("musify-analyzer".into())
                    .spawn(move || run_analyzer(rate, tap_rx, meters, spectrum, stop))
                    .expect("spawn analyzer thread"),
            );
        }

        let mut pipeline = Self {
            rate,
            format,
            mixer: mixer_tx,
            meters,
            output,
            stop,
            threads,
        };
        pipeline.output.play();
        Ok(pipeline)
    }

    pub fn send(&self, msg: MixerMsg) {
        let _ = self.mixer.send(msg);
    }

    pub fn play(&mut self) {
        self.output.play();
    }

    pub fn pause(&mut self) {
        self.output.pause();
    }

    /// Discards audio already queued for the device (used when seeking while paused).
    pub fn flush(&mut self) {
        self.output.flush();
    }

    /// Time the device still plays after the output ring ran empty.
    pub fn device_latency(&self) -> Duration {
        Duration::from_secs_f64(
            f64::from(self.output.latency_frames()) / f64::from(self.rate.max(1)),
        )
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

fn run_analyzer(
    rate: u32,
    mut tap: rtrb::Consumer<f32>,
    meters: Arc<Meters>,
    spectrum: Sender<SpectrumFrame>,
    stop: Arc<AtomicBool>,
) {
    let mut analyzer = SpectrumAnalyzer::new(rate, SPECTRUM_BANDS);
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(SPECTRUM_INTERVAL);
        let available = tap.slots();
        if available > 0
            && let Ok(chunk) = tap.read_chunk(available)
        {
            let (a, b) = chunk.as_slices();
            analyzer.push(a);
            analyzer.push(b);
            chunk.commit_all();
        }
        // Taken even when nobody watches: the first frame must not report an old peak.
        let peak_db = meters.take_peak_db();
        if meters.tap_enabled.load(Ordering::Relaxed) {
            let frame = analyzer.frame(peak_db);
            let _ = spectrum.try_send(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_analyzer_frame_does_not_report_an_old_peak() {
        let (_tap_tx, tap_rx) = rtrb::RingBuffer::<f32>::new(1024);
        let (spectrum_tx, spectrum) = crossbeam_channel::unbounded();
        let meters = Meters::new();
        let stop = Arc::new(AtomicBool::new(false));
        meters.peak_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        let thread = {
            let (meters, stop) = (meters.clone(), stop.clone());
            std::thread::spawn(move || run_analyzer(48_000, tap_rx, meters, spectrum_tx, stop))
        };

        // The loud passage passes while nobody watches.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while meters.peak_bits.load(Ordering::Relaxed) != 0 && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        meters.tap_enabled.store(true, Ordering::Relaxed);
        let frame = spectrum.recv_timeout(Duration::from_secs(5)).unwrap();
        stop.store(true, Ordering::Relaxed);
        thread.join().unwrap();
        assert_eq!(frame.peak_db, -120.0);
    }
}
