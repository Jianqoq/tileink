//! One device stream per game session. Gameplay only queues short cues.
//! The callback mixes a fixed number of voices without allocating per sample.
use super::*;
use cpal::{
    Device, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

#[derive(Message, Clone, Copy)]
pub(super) enum Cue {
    Start,
    Jump,
    Pulse,
    Hurt,
    Clear,
    Prism,
    Victory,
    Dash,
    Warn,
    Note(f32),
}
impl Cue {
    fn voice(self) -> Voice {
        let (pitch, sweep, length) = match self {
            Cue::Start => (330., 660., 0.28),
            Cue::Jump => (270., 380., 0.18),
            Cue::Pulse => (560., -440., 0.28),
            Cue::Hurt => (165., -116., 0.4),
            Cue::Clear => (660., 500., 0.35),
            Cue::Prism => (988., 330., 0.24),
            Cue::Dash => (115., 780., 0.16),
            Cue::Warn => (780., -310., 0.30),
            Cue::Note(freq) => (freq, 0., 0.65),
            Cue::Victory => (523., 1046., 1.),
        };
        Voice {
            volume: if matches!(self, Self::Note(_)) {
                0.17
            } else {
                1.
            },
            pitch,
            sweep,
            length,
            ..Default::default()
        }
    }
}
#[derive(Default, Clone, Copy)]
struct Voice {
    volume: f32,
    pitch: f32,
    sweep: f32,
    length: f32,
    t: f32,
    phase: f32,
}
impl Voice {
    fn sample(&mut self, dt: f32) -> f32 {
        if self.t >= self.length {
            return 0.;
        }
        let u = self.t / self.length;
        let gain = (self.t * 180.).min(1.) * (1. - u).powi(2);
        self.t += dt;
        self.phase += (self.pitch + self.sweep * u) * dt * std::f32::consts::TAU;
        gain * self.volume * (self.phase.sin() + 0.22 * (2. * self.phase).sin()) * 0.16
    }
}
fn stream<T: SizedSample + FromSample<f32>>(
    device: &Device,
    cfg: &StreamConfig,
    rx: Receiver<Cue>,
) -> anyhow::Result<Stream> {
    let (channels, dt) = (cfg.channels as usize, 1. / cfg.sample_rate.0 as f32);
    let mut voices = [Voice::default(); 8];
    let mut next = 0;
    Ok(device.build_output_stream(
        cfg,
        move |out: &mut [T], _| {
            for cue in rx.try_iter().take(voices.len()) {
                voices[next] = cue.voice();
                next = (next + 1) % voices.len();
            }
            for frame in out.chunks_mut(channels) {
                let v: f32 = voices.iter_mut().map(|v| v.sample(dt)).sum();
                frame.fill(T::from_sample(v.clamp(-1., 1.)));
            }
        },
        |e| eprintln!("Cloudstep audio error {e}"),
        None,
    )?)
}
#[derive(Resource)]
pub struct Silent;
struct Output {
    _stream: Stream,
    tx: SyncSender<Cue>,
}
fn open() -> anyhow::Result<Output> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| anyhow::anyhow!("no audio output"))?;
    let cfg = device.default_output_config()?;
    let (tx, rx) = sync_channel(32);
    let s = match cfg.sample_format() {
        SampleFormat::F32 => stream::<f32>(&device, &cfg.config(), rx),
        SampleFormat::I16 => stream::<i16>(&device, &cfg.config(), rx),
        SampleFormat::U16 => stream::<u16>(&device, &cfg.config(), rx),
        SampleFormat::I32 => stream::<i32>(&device, &cfg.config(), rx),
        f => anyhow::bail!("unsupported output format {f}"),
    }?;
    s.play()?;
    Ok(Output { _stream: s, tx })
}
pub(super) fn install(app: &mut App) {
    app.add_systems(FixedUpdate, score)
        .add_message::<Cue>()
        .add_systems(Startup, |w: &mut World| {
            if !w.contains_resource::<Silent>() {
                match open() {
                    Ok(s) => w.insert_non_send(s),
                    Err(e) => eprintln!("Cloudstep running silently ({e})"),
                }
            }
        })
        .add_systems(
            bevy_app::Last,
            |mut cues: MessageReader<Cue>, out: Option<NonSend<Output>>| {
                for cue in cues.read() {
                    if let Some(out) = &out {
                        let _ = out.tx.try_send(*cue);
                    }
                }
            },
        );
}
// Schedule the two original ostinatos on virtual time so pausing doesn't
// accumulate notes. The audio callback only mixes the finite voice pool.
fn score(run: Res<Run>, mut prev: Local<Option<(bool, u32)>>, mut cues: MessageWriter<Cue>) {
    if run.screen != Screen::Playing {
        return;
    }
    let beat = (run.elapsed * if run.night { 3.2 } else { 2.5 }) as u32;
    if *prev == Some((run.night, beat)) {
        return;
    }
    *prev = Some((run.night, beat));
    let notes = if run.night {
        [
            50, 57, 62, 65, 69, 65, 60, 57, 46, 53, 58, 62, 64, 62, 57, 53,
        ]
    } else {
        [
            48, 55, 62, 64, 67, 62, 59, 55, 45, 52, 57, 60, 64, 60, 55, 52,
        ]
    };
    let pitch = notes[beat as usize % notes.len()];
    cues.write(Cue::Note(440. * 2_f32.powf((pitch as f32 - 69.) / 12.)));
}
#[test]
fn every_cue_has_an_attack_and_fades_to_silence() {
    for cue in [
        Cue::Start,
        Cue::Jump,
        Cue::Pulse,
        Cue::Hurt,
        Cue::Clear,
        Cue::Prism,
        Cue::Victory,
        Cue::Dash,
        Cue::Warn,
        Cue::Note(392.),
    ] {
        let mut voice = cue.voice();
        let dt = 1. / 48000.;
        assert_eq!(voice.sample(dt), 0.);
        let energy = (0..50000).map(|_| voice.sample(dt).powi(2)).sum::<f32>();
        assert!(energy > 1. && energy.is_finite());
        assert_eq!(voice.sample(dt), 0.);
    }
}
