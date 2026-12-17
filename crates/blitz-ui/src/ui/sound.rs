//! Short, local UI sounds. Device setup and synthesis stay off the UI thread.
use blitz_plugins::SoundSpec;
use cpal::{
    FromSample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    sync::mpsc::{self, SyncSender},
    time::Duration,
};

#[derive(Default)]
pub(super) struct Player(Option<SyncSender<SoundSpec>>);

impl crate::Blitz {
    pub(crate) fn tab_sound(&mut self) {
        let ui = &self.config.settings.ui;
        if !ui.sounds {
            return;
        }
        let Some((_, sound)) = self
            .shells
            .sounds
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&ui.sound_pack))
            .or_else(|| self.shells.sounds.first())
        else {
            return;
        };
        self.ui.sound.play(*sound);
    }
}

impl Player {
    fn play(&mut self, sound: SoundSpec) {
        if let Some(tx) = &self.0 {
            match tx.try_send(sound) {
                Ok(()) | Err(mpsc::TrySendError::Full(_)) => return,
                Err(mpsc::TrySendError::Disconnected(_)) => {}
            }
        }
        let (tx, rx) = mpsc::sync_channel(2);
        if std::thread::Builder::new()
            .name("blitz-click".into())
            .spawn(move || {
                if let Err(error) = playback(sound, rx) {
                    eprintln!("Tab audio unavailable: {error}");
                }
            })
            .is_ok()
        {
            self.0 = Some(tx);
        }
    }
}

fn playback(
    first: SoundSpec,
    rx: mpsc::Receiver<SoundSpec>,
) -> Result<(), Box<dyn std::error::Error>> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no output device")?;
    let config = device.default_output_config()?;
    let (tx, queue) = mpsc::sync_channel(2);
    tx.send(first)?;
    let stream = match config.sample_format() {
        SampleFormat::F32 => stream::<f32>(&device, config.into(), queue)?,
        SampleFormat::I16 => stream::<i16>(&device, config.into(), queue)?,
        SampleFormat::U16 => stream::<u16>(&device, config.into(), queue)?,
        other => return Err(format!("unsupported sample format {other}").into()),
    };
    stream.play()?;
    // Release the device while idle, including when a laptop changes outputs.
    while let Ok(sound) = rx.recv_timeout(Duration::from_secs(5)) {
        let _ = tx.try_send(sound);
    }
    Ok(())
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    rx: mpsc::Receiver<SoundSpec>,
) -> Result<cpal::Stream, cpal::Error> {
    let channels = config.channels as usize;
    let step = 1. / config.sample_rate as f32;
    let mut voice = None;
    device.build_output_stream(
        config,
        move |buffer: &mut [T], _| {
            if let Ok(sound) = rx.try_recv() {
                voice = Some(Voice::new(sound, step));
            }
            for frame in buffer.chunks_exact_mut(channels) {
                let mut value = 0.;
                if let Some(tap) = &mut voice {
                    value = tap.next();
                    if tap.done() {
                        voice = None;
                    }
                }
                frame.fill(T::from_sample(value));
            }
        },
        |err| eprintln!("Tab audio: {err}"),
        None,
    )
}

// A mechanical key bottoms out, then returns with a slightly brighter impact.
const RETURN: f32 = 0.106;
struct Voice {
    sound: SoundSpec,
    step: f32,
    time: f32,
    noise: u32,
    low: f32,
    high: f32,
    poles: [f32; 2],
}

impl Voice {
    fn new(sound: SoundSpec, step: f32) -> Self {
        let pole = |hz: f32| 1. - (-std::f32::consts::TAU * hz * step).exp();
        Self {
            sound,
            step,
            time: 0.,
            noise: 0xb117_5eed,
            low: 0.,
            high: 0.,
            poles: [pole(1400.), pole(5100.)],
        }
    }

    fn done(&self) -> bool {
        self.time
            >= self.sound.decay_ms as f32 * 0.001
                + if self.sound.clack { RETURN + 0.004 } else { 0. }
    }

    fn next(&mut self) -> f32 {
        let t = self.time;
        self.time += self.step;
        if !self.sound.clack {
            return sample(self.sound, t);
        }
        let release = t >= RETURN;
        let t = if release { t - RETURN } else { t };
        // Difference of two low passes gives the contact a short, band-limited snap.
        let mut snap = 0.;
        if t < 0.006 {
            self.noise ^= self.noise << 13;
            self.noise ^= self.noise >> 17;
            self.noise ^= self.noise << 5;
            let white = self.noise as i32 as f32 / i32::MAX as f32;
            self.low += self.poles[0] * (white - self.low);
            self.high += self.poles[1] * (white - self.high);
            let attack = (t / 0.0005).min(1.);
            snap = (self.high - self.low)
                * attack
                * (-1100. * (t - 0.0005).max(0.)).exp()
                * self.sound.brightness as f32
                * 0.002;
        }
        let age = (t - 0.002).max(0.);
        let length = self.sound.decay_ms as f32 * 0.001;
        if age >= length {
            return snap;
        }
        // Integrate an exponentially falling pitch so the low body has no phase jump.
        let omega = std::f32::consts::TAU * self.sound.pitch as f32;
        let phase = omega * (0.64 * age + 0.36 * 0.005 * (1. - (-age / 0.005).exp()));
        let body = phase.sin() + 0.38 * (omega * 0.73 * (age - 0.001).max(0.)).sin();
        let envelope = (age / 0.002).min(1.) * (-6. * age / length).exp();
        snap + body * envelope * if release { 0.077 } else { 0.071 }
    }
}

fn sample(sound: SoundSpec, t: f32) -> f32 {
    let phase = std::f32::consts::TAU * sound.pitch as f32 * t;
    let decay = (-6000. * t / sound.decay_ms as f32).exp();
    let attack = (t * 1400.).min(1.);
    let body = (phase + 0.8 * (1. - (-400. * t).exp())).sin();
    let tick = (phase * 3.17).sin() * sound.brightness as f32 * 0.01;
    0.055 * attack * decay * (body + tick * decay)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clack_has_two_quiet_impacts_and_a_silent_gap() {
        let sound = blitz_plugins::Catalog::bundled().sounds[0].1;
        let mut voice = Voice::new(sound, 1. / 48000.);
        let mut samples = Vec::new();
        while !voice.done() {
            samples.push(voice.next());
        }
        let peak = |s: &[f32]| s.iter().map(|x| x.abs()).fold(0., f32::max);
        assert_eq!(samples[0], 0.);
        assert!((0.03..0.2).contains(&peak(&samples[..2400])));
        assert_eq!(peak(&samples[2600..5000]), 0.);
        assert!((0.03..0.2).contains(&peak(&samples[5088..])));
    }

    #[test]
    fn taps_start_at_zero_stay_quiet_and_decay() {
        for (_, sound) in blitz_plugins::Catalog::bundled().sounds {
            if sound.clack {
                continue;
            }
            assert_eq!(sample(sound, 0.), 0.);
            let peak = (0..4800)
                .map(|i| sample(sound, i as f32 / 48000.).abs())
                .fold(0., f32::max);
            assert!((0.01..0.1).contains(&peak));
            assert!(sample(sound, sound.decay_ms as f32 / 1000.).abs() < 0.001);
        }
    }
}
