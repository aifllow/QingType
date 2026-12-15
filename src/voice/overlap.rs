use super::{
    RATE,
    decode::{decode, padded},
};
use crate::text::terms;
use sherpa_onnx::OfflineRecognizer;
use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

const RADIUS: usize = RATE * 2;
pub(super) const PAD: usize = RATE * 16 / 100;

// Even a discarded preview holds its slot until inference finishes.
fn speculate<'s, T: Send + 's, F: FnOnce() -> T + Send + 's>(
    scope: &'s thread::Scope<'s, '_>,
    prepare: impl FnOnce() -> F,
) -> Option<thread::ScopedJoinHandle<'s, T>> {
    static BUSY: AtomicBool = AtomicBool::new(false);
    struct Slot;
    impl Drop for Slot {
        fn drop(&mut self) {
            BUSY.store(false, Ordering::Release);
        }
    }
    if BUSY.swap(true, Ordering::Acquire) {
        return None;
    }
    let slot = Slot;
    let task = prepare();
    thread::Builder::new()
        .spawn_scoped(scope, move || {
            let _slot = slot;
            task()
        })
        .ok()
}

pub(super) fn prefetch<'s>(
    scope: &'s thread::Scope<'s, '_>,
    asr: &Arc<OfflineRecognizer>,
    samples: &[f32],
    pad: usize,
) -> Option<thread::ScopedJoinHandle<'s, Option<String>>> {
    speculate(scope, || {
        let audio = padded(samples, pad);
        let asr = asr.clone();
        move || decode(&asr, &audio).map(|r| r.text)
    })
}

#[derive(Default)]
pub(super) struct Clip<'s> {
    onset: Option<usize>,
    eligible: bool,
    job: Option<(usize, thread::ScopedJoinHandle<'s, Option<String>>)>,
}

impl<'s> Clip<'s> {
    pub fn align(&mut self, tokens: &[String], times: &[f32]) {
        if tokens.len() != times.len() {
            self.onset = None;
            return;
        }
        self.onset = tokens.iter().zip(times).find_map(|(word, &time)| {
            (word.bytes().any(|b| b.is_ascii_alphabetic()) && (0.0..=21.).contains(&time))
                .then(|| ((time - 0.28) * RATE as f32).round() as usize)
        });
        // Keep the final crop independent of whether speculation was worthwhile.
        self.eligible = self.job.is_none()
            && self.onset.is_some()
            && terms::english().find(&tokens.concat()).is_some_and(|m| {
                !m.as_str().eq_ignore_ascii_case("sil") && terms::known(m.as_str()).is_none()
            });
    }

    pub fn start(
        &mut self,
        scope: &'s thread::Scope<'s, '_>,
        asr: &Arc<OfflineRecognizer>,
        audio: &[f32],
    ) {
        if !self.eligible || self.job.is_some() {
            return;
        }
        let Some(center) = self.onset else { return };
        if center + RADIUS > audio.len() {
            return;
        }
        let window = &audio[bounds(center, audio.len())];
        self.job = prefetch(scope, asr, window, PAD).map(|job| (center, job));
    }

    pub fn read(
        self,
        center: usize,
        audio: &[f32],
        alternate: &str,
        decode: impl FnOnce(&[f32]) -> String,
    ) -> String {
        let span = self.window(center, audio.len());
        if span.len() == audio.len() {
            return alternate.to_owned();
        }
        if let Some((at, job)) = self.job
            && bounds(at, audio.len()) == span
            && let Ok(Some(value)) = job.join()
        {
            return value;
        }
        decode(&audio[span])
    }

    fn window(&self, center: usize, len: usize) -> Range<usize> {
        let aligned = self.onset.filter(|&t| {
            t.abs_diff(center) <= RATE * 18 / 100 && t + RADIUS < len && center + RADIUS < len
        });
        bounds(aligned.unwrap_or(center), len)
    }
}

fn bounds(center: usize, len: usize) -> Range<usize> {
    center.saturating_sub(RADIUS)..(center + RADIUS).min(len)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discarded_work_holds_the_only_speculative_slot() {
        thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::channel();
            let job = speculate(scope, || move || rx.recv().unwrap()).unwrap();
            assert!(speculate(scope, || -> fn() { panic!("busy slot") }).is_none());
            tx.send(()).unwrap();
            job.join().unwrap();
            speculate(scope, || || ()).unwrap().join().unwrap();
        });
    }

    #[test]
    fn markers_and_known_names_do_not_consume_a_speculation_slot() {
        let mut clip = Clip::default();
        for (left, right) in [(" S", "IL"), (" Git", "Hub")] {
            clip.align(&[left.into(), right.into()], &[3.28, 3.36]);
            assert!(!clip.eligible);
            assert_eq!(clip.window(3 * RATE + 80, 7 * RATE), RATE..5 * RATE);
        }
        clip.align(&[" frame".into()], &[3.28]);
        assert!(clip.eligible);
    }

    #[test]
    fn prefetch_and_replay_select_the_same_samples() {
        thread::scope(|scope| {
            let mut clip = Clip::default();
            clip.align(&["说".into(), " words".into()], &[0.2, 3.28]);
            assert_eq!(clip.window(3 * RATE + 80, 7 * RATE), RATE..5 * RATE);
            let audio = vec![0.; 7 * RATE];
            clip.job = Some((3 * RATE, scope.spawn(|| Some("ready".into()))));
            assert_eq!(clip.read(3 * RATE + 80, &audio, "", |_| panic!()), "ready");
        });
    }

    #[test]
    fn revised_onset_and_short_utterances_cannot_reuse_an_old_clip() {
        thread::scope(|scope| {
            let clip = Clip {
                onset: Some(3 * RATE),
                eligible: true,
                job: Some((3 * RATE, scope.spawn(|| Some("stale".into())))),
            };
            assert_eq!(
                clip.read(4 * RATE, &vec![0.; 7 * RATE], "", |_| "fresh".into()),
                "fresh"
            );
            assert_eq!(
                Clip::default().read(RATE, &vec![0.; 2 * RATE], "full", |_| panic!()),
                "full"
            );
        });
    }
}
