use super::{Message, RATE, Segment, available, evidence, slot};
use crate::config::runtime;
use sherpa_onnx::{
    OfflineQwen3ASRModelConfig, OfflineRecognizer as Offline, OfflineRecognizerConfig,
    OfflineRecognizerResult, OfflineSenseVoiceModelConfig, OnlineRecognizer as Online,
    OnlineRecognizerConfig, OnlineStream, SileroVadModelConfig, VadModelConfig,
    VoiceActivityDetector as Vad,
};
use std::{
    io::{self, BufRead, Read, Write},
    sync::mpsc::{self, Receiver, SyncSender},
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

pub(super) fn decode(
    model: &Offline,
    samples: &[f32],
    pad: Option<usize>,
) -> Option<OfflineRecognizerResult> {
    let stream = model.create_stream();
    let padded;
    let data = if let Some(pad) = pad {
        let mut combined = Vec::with_capacity(pad + samples.len() + RATE);
        combined.extend_from_slice(&SILENCE[..pad]);
        combined.extend_from_slice(samples);
        combined.extend_from_slice(&SILENCE);
        padded = combined;
        &padded[..]
    } else {
        samples
    };
    stream.accept_waveform(RATE as i32, data);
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
    fn begin(model: String, hints: String) -> Self {
        let (requests, tasks) = mpsc::sync_channel::<Request>(1);
        let (results, answers) = mpsc::channel();
        thread::spawn(move || {
            let Some(_guard) = slot(if model == "qwen17" { 5120 } else { 3328 }) else {
                return;
            };
            let Some(asr) = offline(&model, hints, 2) else {
                return;
            };
            for job in tasks {
                if let Some(second) = decode(&asr, &job.audio, None) {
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
struct Phrase {
    audio: Vec<f32>,
    stream: Option<OnlineStream>,
    live: String,
    visible: String,
    pending: String,
    due: usize,
    recheck: Option<usize>,
}

impl Phrase {
    fn update(
        &mut self,
        online: &Online,
        offline: Option<&Offline>,
        finish: bool,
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
        if changed && let Some(hypothesis) = online.get_result(stream) {
            let latest = evidence::strip(&hypothesis.text);
            if !latest.is_empty() && latest != self.live {
                self.live = latest;
                if finish {
                    return Ok(());
                }
                let (mut text, echo) = evidence::preview(
                    &self.live,
                    &hypothesis.tokens,
                    hypothesis.timestamps.as_deref().unwrap_or(&[]),
                );
                if echo {
                    self.recheck.get_or_insert(now);
                }
                if let Some(next) = self.recheck
                    && let Some(asr) = offline
                {
                    if now < next {
                        return Ok(());
                    }
                    let start = Instant::now();
                    if let Some(correction) = decode(asr, &self.audio, Some(0)) {
                        text = correction
                            .text
                            .trim_end_matches(['。', '，', '！', '？'])
                            .to_owned();
                    }
                    self.recheck = (start.elapsed() < Duration::from_millis(900))
                        .then_some(now + (RATE * 9 / 10).max(now * 3 / 40));
                }
                if self.pending.is_empty() || !text.starts_with(&self.pending) {
                    self.due = now
                        + if text.starts_with(&self.visible) {
                            2 * FRAME
                        } else {
                            5 * FRAME
                        };
                }
                self.pending = text;
            }
        }
        if !finish && now >= self.due && !self.visible.starts_with(&self.pending) {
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
    let loader = thread::spawn(move || {
        let cores = thread::available_parallelism().map_or(2, usize::from);
        let asr = offline("sense", String::new(), (cores / 2).clamp(1, 8) as i32);
        if smart {
            crate::text::lexicon::current();
        }
        asr
    });
    let (online, vad) = online()?;
    run(source, &online, &vad, None, Some(loader), model, hints)
}

pub fn transcribe(paths: impl Iterator<Item = String>) -> io::Result<()> {
    let model =
        offline("sense", String::new(), 2).ok_or_else(|| io::Error::other("缺少听写模型"))?;
    let (online, vad) = online()?;
    for path in paths {
        let super::capture::Input::Wav(wav) =
            super::capture::Input::wav(std::path::Path::new(&path))?
        else {
            unreachable!()
        };
        vad.reset();
        run(
            wav,
            &online,
            &vad,
            Some(&model),
            None,
            Some("sense".into()),
            String::new(),
        )?;
    }
    Ok(())
}

fn run(
    mut source: impl Read,
    online: &Online,
    vad: &Vad,
    loaded: Option<&Offline>,
    mut loader: Option<thread::JoinHandle<Option<Offline>>>,
    model: Option<String>,
    hints: String,
) -> io::Result<()> {
    let smart = model.is_some();
    let mut optional = model
        .filter(|m| matches!(m.as_str(), "qwen06" | "qwen17") && available(m))
        .map(|m| (m, hints));
    let mut review = None;
    let mut offline = None;
    let mut phrase = Phrase::default();
    let (mut total, mut silent, mut energy, mut id) = (0usize, 0usize, 0f32, 0usize);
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
                    keep: total - phrase.audio.len(),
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
            offline = loader.take().and_then(|h| h.join().ok().flatten());
        }
        let recognizer = loaded.or(offline.as_ref());
        if !boundary {
            phrase.update(online, recognizer, false)?;
        }
        if boundary && phrase.stream.is_some() {
            // Flushing the final streaming frames and decoding the complete audio
            // use different models. Join both before voting on any spelling.
            let audio = std::mem::take(&mut phrase.audio);
            let parallel =
                loaded.is_none() && thread::available_parallelism().is_ok_and(|n| n.get() >= 12);
            let speculate = parallel
                && (phrase.live.is_empty() || phrase.live.bytes().any(|b| b.is_ascii_alphabetic()));
            let complete =
                || recognizer.and_then(|asr| evidence::correct(asr, &audio, smart, speculate));
            let result = thread::scope(|scope| {
                let job = if parallel && recognizer.is_some() {
                    thread::Builder::new().spawn_scoped(scope, complete).ok()
                } else {
                    None
                };
                phrase.update(online, None, true)?;
                match job {
                    Some(job) => job.join().map_err(|_| io::Error::other("复听中断")),
                    None => Ok(complete()),
                }
            })?;
            let mut part = result.unwrap_or_else(|| Segment {
                raw: phrase.live.clone(),
                prepared: phrase.live.clone(),
                ..Segment::default()
            });
            if part.raw.chars().any(char::is_alphanumeric) {
                if (optional.is_some() || review.is_some())
                    && evidence::needs_review(&part.raw, &phrase.live)
                {
                    if let Some((name, mut words)) = optional.take() {
                        crate::text::lexicon::current().hotwords(&mut words, &part.raw);
                        review = Some(Review::begin(name, words));
                    }
                    if let Some(review) = &review {
                        let _ = review.requests.try_send(Request { id, audio });
                    }
                }
                part.live = phrase.live;
                part.forced = forced;
                send(Message::Segment { end: total, part })?;
                id += 1;
            } else {
                send(Message::Partial(String::new()))?;
            }
            phrase = Phrase::default();
            vad.reset();
        }
        if done {
            break;
        }
    }
    let edits = if let Some(review) = review {
        send(Message::Checking)?;
        review.finish()
    } else {
        vec![]
    };
    send(Message::Done(silent >= 30 * RATE, edits))
}
