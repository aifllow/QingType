use super::{
    Message, RATE, Segment, available, evidence,
    overlap::{self, Clip},
    slot,
    timeline::Track,
};
use crate::config::runtime;
use sherpa_onnx::{
    OfflineQwen3ASRModelConfig, OfflineRecognizer as Offline, OfflineRecognizerConfig,
    OfflineRecognizerResult, OfflineSenseVoiceModelConfig, OnlineRecognizer as Online,
    OnlineRecognizerConfig, OnlineStream, SileroVadModelConfig, VadModelConfig,
    VoiceActivityDetector as Vad,
};
use std::{
    io::{self, BufRead, Read, Write},
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

const FRAME: usize = 512;
const PREROLL: usize = 32 * FRAME;
const LIMIT: usize = 20 * RATE;
static SILENCE: [f32; RATE] = [0.; RATE];
pub(super) const STREAM: [&str; 5] = [
    "stream/tokens.txt",
    "stream/encoder-epoch-99-avg-1.int8.onnx",
    "stream/decoder-epoch-99-avg-1.int8.onnx",
    "stream/joiner-epoch-99-avg-1.int8.onnx",
    "stream/silero_vad.onnx",
];

fn path(name: &str) -> Option<String> {
    runtime().join(name).into_os_string().into_string().ok()
}

fn offline(name: &str, hints: String, threads: i32) -> Option<Offline> {
    let mut cfg = OfflineRecognizerConfig::default();
    cfg.model_config.num_threads = threads;
    cfg.decoding_method = Some("greedy_search".into());
    if name == "sense" {
        cfg.model_config.tokens = path("tokens.txt");
        cfg.model_config.sense_voice = OfflineSenseVoiceModelConfig {
            model: path("model.int8.onnx"),
            language: Some("auto".into()),
            use_itn: true,
        };
    } else {
        let variant = |file: &str| path(&format!("asr-{}/{}", &name[4..], file));
        cfg.feat_config.feature_dim = 128;
        cfg.model_config.qwen3_asr = OfflineQwen3ASRModelConfig {
            conv_frontend: variant("conv_frontend.onnx"),
            encoder: variant("encoder.int8.onnx"),
            decoder: variant("decoder.int8.onnx"),
            tokenizer: variant("tokenizer"),
            max_total_len: 640,
            max_new_tokens: 192,
            temperature: 1e-6,
            top_p: 0.8,
            seed: 42,
            hotwords: Some(hints),
        };
    }
    Offline::create(&cfg)
}

pub(super) fn padded(samples: &[f32], pad: usize) -> Vec<f32> {
    let mut audio = Vec::with_capacity(pad + samples.len() + RATE);
    audio.extend_from_slice(&SILENCE[..pad]);
    audio.extend_from_slice(samples);
    audio.extend_from_slice(&SILENCE);
    audio
}

pub(super) fn decode(model: &Offline, samples: &[f32]) -> Option<OfflineRecognizerResult> {
    let stream = model.create_stream();
    stream.accept_waveform(RATE as i32, samples);
    model.decode(&stream);
    let mut out = stream.get_result()?;
    out.text = evidence::strip(&out.text);
    Some(out)
}

fn online() -> io::Result<(Online, Vad)> {
    let mut cfg = OnlineRecognizerConfig::default();
    cfg.model_config.num_threads = 1;
    cfg.model_config.model_type = Some("zipformer".into());
    cfg.model_config.tokens = path(STREAM[0]);
    cfg.model_config.transducer.encoder = path(STREAM[1]);
    cfg.model_config.transducer.decoder = path(STREAM[2]);
    cfg.model_config.transducer.joiner = path(STREAM[3]);
    cfg.decoding_method = Some("greedy_search".into());
    let vad = VadModelConfig {
        silero_vad: SileroVadModelConfig {
            model: path(STREAM[4]),
            threshold: 0.5,
            min_silence_duration: 0.95,
            min_speech_duration: 0.16,
            window_size: FRAME as i32,
            max_speech_duration: 16.,
        },
        sample_rate: RATE as i32,
        num_threads: 1,
        ..Default::default()
    };
    Online::create(&cfg)
        .zip(Vad::create(&vad, 22.))
        .ok_or_else(|| io::Error::other("无法加载听写模型"))
}

struct Request {
    id: usize,
    audio: Vec<f32>,
}

struct Review {
    requests: SyncSender<Request>,
    answers: Receiver<(usize, String)>,
}

impl Review {
    fn begin<'s>(scope: &'s thread::Scope<'s, '_>, model: String, hints: String) -> Self {
        let (requests, tasks) = mpsc::sync_channel::<Request>(1);
        let (results, answers) = mpsc::channel();
        scope.spawn(move || {
            let Some(_guard) = slot(if model == "qwen17" { 5120 } else { 3328 }) else {
                return;
            };
            let Some(asr) = offline(&model, hints, 2) else {
                return;
            };
            for job in tasks {
                if let Some(second) = decode(&asr, &job.audio) {
                    let _ = results.send((job.id, second.text));
                }
            }
        });
        Self { requests, answers }
    }

    fn finish(self) -> Vec<(usize, String)> {
        drop(self.requests);
        let deadline = Instant::now() + Duration::from_secs(8);
        std::iter::from_fn(|| {
            self.answers
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .ok()
        })
        .collect()
    }
}

#[derive(Default)]
enum Preview<'s> {
    #[default]
    Live,
    Due(usize),
    Checking(usize, thread::ScopedJoinHandle<'s, Option<String>>),
    Limited,
}

impl Preview<'_> {
    fn room_for_clip(&self, now: usize) -> bool {
        matches!(self, Self::Live)
            || matches!(self, Self::Due(next) if next.saturating_sub(now) >= RATE / 2)
    }

    fn poll(&mut self, now: usize) -> Option<String> {
        let Self::Checking(at, job) = self else {
            return None;
        };
        if now >= *at + RATE * 9 / 10 {
            *self = Self::Limited;
            return None;
        }
        if !job.is_finished() {
            return None;
        }
        let Self::Checking(at, job) = std::mem::take(self) else {
            unreachable!()
        };
        let text = job.join().ok()??;
        *self = Self::Due(at + (RATE * 9 / 10).max(at * 3 / 40));
        let clean = text.trim_end_matches(['。', '，', '！', '？']);
        (!clean.is_empty()).then(|| clean.to_owned())
    }
}

#[derive(Default)]
struct Phrase<'s> {
    audio: Vec<f32>,
    stream: Option<OnlineStream>,
    live: String,
    visible: String,
    pending: String,
    due: usize,
    preview: Preview<'s>,
    track: Track,
    clip: Clip<'s>,
}

impl<'s> Phrase<'s> {
    fn queue(&mut self, text: String) {
        if self.pending.is_empty() || !text.starts_with(&self.pending) {
            self.due = self.audio.len()
                + if self.visible.is_empty() {
                    0
                } else if text.starts_with(&self.visible) {
                    2 * FRAME
                } else {
                    5 * FRAME
                };
        }
        self.pending = text;
    }

    fn update(
        &mut self,
        scope: &'s thread::Scope<'s, '_>,
        online: &Online,
        offline: Option<&Arc<Offline>>,
        finish: bool,
        publish: bool,
    ) -> io::Result<()> {
        let Some(stream) = &self.stream else {
            return Ok(());
        };
        if finish {
            stream.accept_waveform(RATE as i32, &SILENCE[..RATE / 2]);
            stream.input_finished();
        }
        let mut changed = false;
        while online.is_ready(stream) {
            online.decode(stream);
            changed = true;
        }
        let now = self.audio.len();
        if (finish || changed)
            && let Some(hypothesis) = online.get_result(stream)
        {
            let latest = evidence::strip(&hypothesis.text);
            self.clip.align(
                &hypothesis.tokens,
                hypothesis.timestamps.as_deref().unwrap_or(&[]),
            );
            if finish {
                if !latest.is_empty() {
                    self.live = latest;
                    self.track = Track::new(
                        &hypothesis.tokens,
                        hypothesis.timestamps.as_deref().unwrap_or(&[]),
                        0.,
                    )
                    .unwrap_or_default();
                }
                return Ok(());
            }
            if !latest.is_empty() && latest != self.live {
                self.live = latest;
                let (text, echo) = evidence::preview(
                    &self.live,
                    &hypothesis.tokens,
                    hypothesis.timestamps.as_deref().unwrap_or(&[]),
                );
                if echo && offline.is_some() && matches!(self.preview, Preview::Live) {
                    self.preview = Preview::Due(now);
                }
                if matches!(self.preview, Preview::Live | Preview::Limited) {
                    self.queue(text);
                }
            }
        }
        if finish {
            return Ok(());
        }
        if let Some(text) = self.preview.poll(now) {
            self.queue(text);
        }
        if let Preview::Due(next) = self.preview
            && now >= next
            && let Some(asr) = offline
        {
            self.preview = match overlap::prefetch(scope, asr, &self.audio, 0) {
                Some(job) => Preview::Checking(now, job),
                None => Preview::Due(now + 4 * FRAME),
            };
        }
        if publish && now >= self.due && !self.visible.starts_with(&self.pending) {
            self.visible = std::mem::take(&mut self.pending);
            send(Message::Partial(self.visible.clone()))?;
        }
        Ok(())
    }
}

fn send(message: Message) -> io::Result<()> {
    writeln!(io::stdout().lock(), "{}", serde_json::to_string(&message)?)
}

fn read_frame(source: &mut impl Read, frame: &mut [f32; FRAME]) -> io::Result<usize> {
    let mut raw = [0; FRAME * 2];
    let mut n = 0;
    while n < raw.len() {
        let read = source.read(&mut raw[n..])?;
        if read == 0 {
            break;
        }
        n += read;
    }
    for (value, pair) in frame.iter_mut().zip(raw.as_chunks::<2>().0) {
        *value = i16::from_le_bytes(*pair) as f32 / 32768.;
    }
    Ok(n / 2)
}

pub fn worker() -> io::Result<()> {
    let mut source = io::stdin().lock();
    let mut header = String::new();
    source.read_line(&mut header)?;
    let (model, hints): (Option<String>, String) = serde_json::from_str(&header)?;
    let smart = model.is_some();
    // Only the interactive recognizer gets a short CPU burst. Batch replay already
    // runs several workers, and the optional review can overlap the main pass.
    // Publish Done before draining native tasks, but never let them outlive the worker.
    thread::scope(|scope| {
        let loader = scope.spawn(move || {
            let cores = thread::available_parallelism().map_or(2, usize::from);
            let asr = offline("sense", String::new(), (cores / 2).clamp(1, 8) as i32).map(Arc::new);
            if smart {
                crate::text::lexicon::current();
            }
            asr
        });
        let (online, vad) = online()?;
        run(
            scope,
            source,
            &online,
            &vad,
            None,
            Some(loader),
            (model, hints),
        )
    })
}

pub fn transcribe(paths: impl Iterator<Item = String>) -> io::Result<()> {
    let model = offline("sense", String::new(), 2)
        .map(Arc::new)
        .ok_or_else(|| io::Error::other("缺少听写模型"))?;
    let (online, vad) = online()?;
    for path in paths {
        let super::capture::Input::Wav(wav) =
            super::capture::Input::wav(std::path::Path::new(&path))?
        else {
            unreachable!()
        };
        vad.reset();
        thread::scope(|scope| {
            run(
                scope,
                wav,
                &online,
                &vad,
                Some(model.clone()),
                None,
                (Some("sense".into()), String::new()),
            )
        })?;
    }
    Ok(())
}

struct Chunk<'s> {
    heard: Option<evidence::Heard>,
    audio: Vec<f32>,
    live: String,
    track: Track,
    clip: Clip<'s>,
    end: usize,
    forced: bool,
}

struct Decoded {
    part: Segment,
    audio: Vec<f32>,
    end: usize,
}

impl Chunk<'_> {
    fn decode(self, asr: Option<&Offline>, smart: bool, parallel: bool) -> Decoded {
        let mut part = asr
            .and_then(|m| {
                let mixed =
                    self.live.is_empty() || self.live.bytes().any(|b| b.is_ascii_alphabetic());
                let heard = self
                    .heard
                    .or_else(|| evidence::listen(m, &self.audio, smart && parallel && mixed))?;
                evidence::correct(m, &self.audio, smart, &self.live, heard, self.clip)
            })
            .unwrap_or_else(|| Segment {
                raw: self.live.clone(),
                prepared: self.live.clone(),
                ..Segment::default()
            });
        if !part.timeline.is_empty() {
            part.timeline.push(self.track);
        }
        part.live = self.live;
        part.forced = self.forced;
        Decoded {
            part,
            audio: self.audio,
            end: self.end,
        }
    }
}

#[derive(Default)]
struct Output<'s> {
    pending: Option<(usize, thread::ScopedJoinHandle<'s, Decoded>)>,
    optional: Option<(String, String)>,
    review: Option<Review>,
    id: usize,
}

impl<'s> Output<'s> {
    // Capture must retain the oldest unfinished audio for a possible worker retry.
    fn keep(&self, current: usize) -> usize {
        self.pending.as_ref().map_or(current, |(start, _)| *start)
    }

    fn ready(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(_, job)| job.is_finished())
    }

    fn flush(&mut self, scope: &'s thread::Scope<'s, '_>) -> io::Result<()> {
        if let Some((_, job)) = self.pending.take() {
            self.send(scope, job.join().map_err(|_| io::Error::other("复听中断"))?)?;
        }
        Ok(())
    }

    fn send(
        &mut self,
        scope: &'s thread::Scope<'s, '_>,
        Decoded { part, audio, end }: Decoded,
    ) -> io::Result<()> {
        if !part.raw.chars().any(char::is_alphanumeric) {
            return send(Message::Partial(String::new()));
        }
        if (self.optional.is_some() || self.review.is_some())
            && evidence::needs_review(&part.raw, &part.live)
        {
            if let Some((name, mut words)) = self.optional.take() {
                crate::text::lexicon::current().hotwords(&mut words, &part.raw);
                self.review = Some(Review::begin(scope, name, words));
            }
            if let Some(review) = &self.review {
                let _ = review.requests.try_send(Request { id: self.id, audio });
            }
        }
        self.id += 1;
        send(Message::Segment { end, part })
    }
}

fn run<'s>(
    scope: &'s thread::Scope<'s, '_>,
    mut source: impl Read,
    online: &Online,
    vad: &Vad,
    mut loaded: Option<Arc<Offline>>,
    mut loader: Option<thread::ScopedJoinHandle<'s, Option<Arc<Offline>>>>,
    (model, hints): (Option<String>, String),
) -> io::Result<()> {
    let smart = model.is_some();
    let realtime = loader.is_some();
    let parallel = realtime && thread::available_parallelism().is_ok_and(|n| n.get() >= 12);
    let mut output = Output {
        optional: model
            .filter(|m| matches!(m.as_str(), "qwen06" | "qwen17") && available(m))
            .map(|m| (m, hints)),
        ..Output::default()
    };
    let mut phrase = Phrase::default();
    let (mut total, mut silent, mut energy) = (0usize, 0usize, 0f32);
    let mut frame = [0.; FRAME];
    loop {
        let n = read_frame(&mut source, &mut frame)?;
        total += n;
        if n > 0 {
            vad.accept_waveform(&frame);
            silent = if vad.detected() { 0 } else { silent + n };
            if phrase.stream.is_none() && vad.detected() {
                let stream = online.create_stream();
                if !phrase.audio.is_empty() {
                    stream.accept_waveform(RATE as i32, &phrase.audio);
                }
                phrase.stream = Some(stream);
            }
            if let Some(stream) = &phrase.stream {
                stream.accept_waveform(RATE as i32, &frame);
            } else if phrase.audio.len() >= PREROLL {
                phrase.audio.drain(..FRAME);
            }
            phrase.audio.extend_from_slice(&frame[..n]);
            energy += frame.iter().map(|v| v * v).sum::<f32>();
            if total.is_multiple_of(FRAME * 5) {
                let rms = (energy / (FRAME * 5) as f32).sqrt() * 32768.;
                let volume = (1. + rms / 280.).log2().min(5.) as u8;
                send(Message::Level {
                    keep: output.keep(total - phrase.audio.len()),
                    volume,
                    idle: (silent / RATE) as u32,
                })?;
                energy = 0.;
            }
        }
        let done = n < FRAME || silent >= 30 * RATE;
        let forced = phrase.audio.len() >= LIMIT;
        let boundary = done || !vad.is_empty() || forced;
        if loader
            .as_ref()
            .is_some_and(|h| h.is_finished() || (boundary && phrase.stream.is_some()))
        {
            loaded = loader.take().and_then(|h| h.join().ok().flatten());
        }
        let closing = boundary && phrase.stream.is_some();
        if done || closing || output.ready() {
            output.flush(scope)?;
        }
        if !boundary {
            let preview = if realtime && output.pending.is_none() {
                loaded.as_ref()
            } else {
                None
            };
            phrase.update(scope, online, preview, false, output.pending.is_none())?;
            if parallel
                && smart
                && phrase.preview.room_for_clip(phrase.audio.len())
                && let Some(asr) = preview
            {
                phrase.clip.start(scope, asr, &phrase.audio);
            }
        }
        if closing {
            let audio = std::mem::take(&mut phrase.audio);
            // The final streaming frames and the padded recordings are independent.
            let heard = thread::scope(|local| {
                let job = if done
                    && parallel
                    && let Some(asr) = loaded.as_ref()
                {
                    let mixed = phrase.live.is_empty()
                        || phrase.live.bytes().any(|b| b.is_ascii_alphabetic());
                    let samples = &audio;
                    thread::Builder::new()
                        .spawn_scoped(local, move || {
                            evidence::listen(asr, samples, smart && mixed)
                        })
                        .ok()
                } else {
                    None
                };
                phrase.update(scope, online, None, true, false)?;
                Ok::<_, io::Error>(job.and_then(|j| j.join().ok().flatten()))
            })?;
            let start = total - audio.len();
            let chunk = Chunk {
                heard,
                audio,
                live: std::mem::take(&mut phrase.live),
                track: std::mem::take(&mut phrase.track),
                clip: std::mem::take(&mut phrase.clip),
                end: total,
                forced,
            };
            let (tx, rx) = mpsc::channel::<Chunk>();
            if realtime
                && !done
                && let Some(asr) = loaded.clone()
                && let Ok(job) = thread::Builder::new().spawn_scoped(scope, move || {
                    rx.recv()
                        .expect("录音片段")
                        .decode(Some(&asr), smart, parallel)
                })
            {
                tx.send(chunk).map_err(|_| io::Error::other("复听中断"))?;
                output.pending = Some((start, job));
            } else {
                output.send(scope, chunk.decode(loaded.as_deref(), smart, parallel))?;
            }
            phrase = Phrase::default();
            vad.reset();
        }
        if done {
            break;
        }
    }
    let edits = if let Some(review) = output.review {
        send(Message::Checking)?;
        review.finish()
    } else {
        vec![]
    };
    send(Message::Done(silent >= 30 * RATE, edits))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_audio_preserves_both_silence_offsets() {
        for samples in [&[][..], &[-1., -0., 0.25, 1.][..]] {
            let full = padded(samples, RATE);
            for pad in [0, overlap::PAD, RATE] {
                let view = &full[RATE - pad..];
                assert_eq!(view, padded(samples, pad));
                assert_eq!(&view[..pad], &SILENCE[..pad]);
                assert_eq!(&view[pad..pad + samples.len()], samples);
                assert_eq!(&view[pad + samples.len()..], &SILENCE);
            }
        }
    }

    #[test]
    fn the_first_preview_does_not_wait_for_a_replacement() {
        let mut p = Phrase {
            audio: vec![0.; RATE],
            ..Default::default()
        };
        p.queue("试".into());
        assert_eq!(p.due, RATE);
        p.visible = std::mem::take(&mut p.pending);
        p.queue("试试".into());
        assert_eq!(p.due, RATE + 2 * FRAME);
        p.queue("测试".into());
        assert_eq!(p.due, RATE + 5 * FRAME);
    }

    #[test]
    fn an_upcoming_preview_has_priority_over_a_clip() {
        let p = Preview::Due(2 * RATE);
        assert!(p.room_for_clip(RATE));
        assert!(!p.room_for_clip(2 * RATE - FRAME));
        assert!(!p.room_for_clip(2 * RATE));
        assert!(!Preview::Limited.room_for_clip(0));
    }

    #[test]
    fn empty_preview_preserves_the_next_offline_check() {
        thread::scope(|scope| {
            let job = scope.spawn(|| Some("。".into()));
            while !job.is_finished() {
                thread::yield_now();
            }
            let mut preview = Preview::Checking(0, job);
            assert!(preview.poll(FRAME).is_none());
            assert!(matches!(preview, Preview::Due(_)));
        });
    }

    #[test]
    fn slow_previews_do_not_replace_new_speech() {
        thread::scope(|scope| {
            let mut preview = Preview::Checking(0, scope.spawn(|| Some("旧稿".into())));
            assert!(preview.poll(RATE).is_none());
            assert!(matches!(preview, Preview::Limited));
        });
    }

    #[test]
    fn replay_keeps_unconfirmed_audio_even_when_the_job_finishes() {
        thread::scope(|scope| {
            let mut output = Output::default();
            assert_eq!(output.keep(23), 23);
            output.pending = Some((
                23,
                scope.spawn(|| Decoded {
                    part: Segment::default(),
                    audio: vec![],
                    end: 100,
                }),
            ));
            assert_eq!(output.keep(100), 23);
            while !output.ready() {
                thread::yield_now();
            }
            assert_eq!(output.keep(140), 23);
            output.flush(scope).unwrap();
            assert_eq!(output.keep(140), 140);
        });
    }
}
