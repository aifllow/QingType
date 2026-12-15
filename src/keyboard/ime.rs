use std::{
    ffi::c_void,
    ptr::NonNull,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
};

unsafe extern "C" {
    fn sentence_new(nbest: u32) -> *mut c_void;
    fn sentence_clear(ime: *mut c_void);
    fn sentence_free(ime: *mut c_void);
    fn sentence_initials(
        ime: *mut c_void,
        keys: *const u8,
        len: usize,
        out: *mut u8,
        capacity: usize,
    ) -> usize;
    fn sentence_read(
        ime: *mut c_void,
        keys: *const u8,
        len: usize,
        out: *mut u8,
        capacity: usize,
        margin: *mut f32,
    ) -> usize;
}

struct Session(NonNull<c_void>);

impl Session {
    fn new(nbest: u32) -> Option<Self> {
        NonNull::new(unsafe { sentence_new(nbest) }).map(Self)
    }

    fn clear(&mut self) {
        unsafe { sentence_clear(self.0.as_ptr()) }
    }

    fn initials(&mut self, keys: &str) -> Option<String> {
        let mut buf = [0; 18];
        let n = unsafe {
            sentence_initials(
                self.0.as_ptr(),
                keys.as_ptr(),
                keys.len(),
                buf.as_mut_ptr(),
                buf.len(),
            )
        };
        let word = std::str::from_utf8(buf.get(..n)?).ok()?;
        (n > 0 && word.chars().count() == keys.len()).then(|| word.into())
    }

    fn read(&mut self, keys: &str, buf: &mut [u8; 1024], margin: &mut f32) -> usize {
        unsafe {
            sentence_read(
                self.0.as_ptr(),
                keys.as_ptr(),
                keys.len(),
                buf.as_mut_ptr(),
                buf.len(),
                margin,
            )
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { sentence_free(self.0.as_ptr()) }
    }
}

type Beam = (Box<[u8; 1024]>, usize, f32);
enum Job {
    Decode(String, SyncSender<Beam>),
    Initials(String, SyncSender<Option<String>>),
    Clear,
}

enum Engine {
    Local(Session),
    Worker(SyncSender<Job>),
}

pub struct Sentences {
    engine: Engine,
    pending: Option<(String, Receiver<Beam>)>,
    pub margin: f32,
}

impl Sentences {
    pub fn new(nbest: u32) -> Option<Self> {
        let worker = std::thread::available_parallelism().is_ok_and(|n| n.get() > 1);
        Self::open(nbest, worker)
    }

    pub(super) fn open(nbest: u32, worker: bool) -> Option<Self> {
        let engine = if worker && let Some(jobs) = Self::worker(nbest) {
            Engine::Worker(jobs)
        } else {
            Engine::Local(Session::new(nbest)?)
        };
        Some(Self {
            engine,
            pending: None,
            margin: 0.,
        })
    }

    fn worker(nbest: u32) -> Option<SyncSender<Job>> {
        // A clear and the next prediction can arrive together.
        let (jobs, queue) = sync_channel::<Job>(2);
        let (ready, started) = sync_channel(0);
        std::thread::Builder::new()
            .name("sentence".into())
            .spawn(move || {
                let Some(mut session) = Session::new(nbest) else {
                    return;
                };
                let _ = ready.send(());
                for job in queue {
                    match job {
                        Job::Clear => session.clear(),
                        Job::Initials(keys, reply) => {
                            let _ = reply.send(session.initials(&keys));
                        }
                        Job::Decode(keys, reply) => {
                            let mut buf = Box::new([0; 1024]);
                            let mut margin = 0.;
                            let size = session.read(&keys, &mut buf, &mut margin);
                            let _ = reply.send((buf, size, margin));
                        }
                    }
                }
            })
            .ok()?;
        started.recv().ok()?;
        Some(jobs)
    }

    pub(super) fn initials(&mut self, keys: &str) -> Option<String> {
        match &mut self.engine {
            Engine::Local(session) => session.initials(keys),
            Engine::Worker(jobs) => {
                let (tx, rx) = sync_channel(1);
                jobs.try_send(Job::Initials(keys.into(), tx)).ok()?;
                rx.recv_timeout(std::time::Duration::from_millis(1)).ok()?
            }
        }
    }

    pub fn clear(&mut self) {
        self.pending = None;
        match &mut self.engine {
            Engine::Local(session) => session.clear(),
            Engine::Worker(jobs) => {
                let _ = jobs.send(Job::Clear);
            }
        }
    }

    // Each request owns its reply channel. A dropped receiver discards a stale result.
    pub fn prefetch(&mut self, keys: &str) {
        if self.parallel() && !self.pending(keys) {
            self.request(keys, false);
        }
    }

    fn request(&mut self, keys: &str, required: bool) {
        if let Engine::Worker(jobs) = &self.engine {
            let (tx, rx) = sync_channel(1);
            let job = Job::Decode(keys.into(), tx);
            let sent = if required {
                jobs.send(job).is_ok()
            } else {
                jobs.try_send(job).is_ok()
            };
            self.pending = sent.then(|| (keys.into(), rx));
        }
    }

    pub(super) fn parallel(&self) -> bool {
        matches!(self.engine, Engine::Worker(_))
    }

    fn pending(&self, keys: &str) -> bool {
        self.pending.as_ref().is_some_and(|(code, _)| code == keys)
    }

    fn read(&mut self, keys: &str, buf: &mut [u8; 1024]) -> usize {
        if let Engine::Local(session) = &mut self.engine {
            return session.read(keys, buf, &mut self.margin);
        }
        if !self.pending(keys) {
            self.request(keys, true);
        }
        let Some((data, size, margin)) = self.pending.take().and_then(|(_, rx)| rx.recv().ok())
        else {
            return 0;
        };
        self.margin = margin;
        buf[..size].copy_from_slice(&data[..size]);
        size
    }

    pub fn decode<'a>(
        &mut self,
        keys: &str,
        buf: &'a mut [u8; 1024],
    ) -> impl Iterator<Item = (&'a str, &'a str)> + use<'a> {
        let size = self.read(keys, buf);
        let mut fields = std::str::from_utf8(&buf[..size])
            .unwrap_or_default()
            .split_terminator('\0');
        std::iter::from_fn(move || Some((fields.next()?, fields.next()?)))
    }
}

#[test]
fn incremental_decoding_matches_new_context_after_edits() {
    let mut live = Sentences::open(4, true).unwrap();
    let mut fresh = Sentences::open(4, false).unwrap();
    live.prefetch("mingtianxiawu");
    for keys in [
        "jintianxiawu",
        "jintianxiawuyou",
        "jintianxiawuyoukong",
        "jintianxiawuyoukong",
        "jintianxiawu",
        "liu'dian'ban'chu'fa",
        "qingquerenhuiyishijian",
    ] {
        fresh.clear();
        live.prefetch(keys);
        let mut a = [0; 1024];
        let mut b = [0; 1024];
        let expected = fresh.decode(keys, &mut a).collect::<Vec<_>>();
        assert!(!expected.is_empty());
        assert_eq!(live.decode(keys, &mut b).collect::<Vec<_>>(), expected);
        assert_eq!(live.margin, fresh.margin);
    }
}

#[test]
fn superseded_predictions_are_never_reused() {
    let mut model = Sentences::open(4, true).unwrap();
    let mut buf = [0; 1024];
    for clear in [false, true] {
        model.prefetch("jintianxiawu");
        if clear {
            model.clear();
        }
        let (_, sound) = model.decode("nihaoshijie", &mut buf).next().unwrap();
        assert_eq!(sound, "ni'hao'shi'jie");
    }
}

#[test]
fn optional_search_skips_a_full_queue() {
    let (jobs, queue) = sync_channel(1);
    jobs.send(Job::Clear).unwrap();
    let mut model = Sentences {
        engine: Engine::Worker(jobs),
        pending: None,
        margin: 0.,
    };
    model.prefetch("qingniqueren");
    assert!(model.pending.is_none());
    assert!(model.initials("hjbj").is_none());
    assert!(matches!(queue.try_recv(), Ok(Job::Clear)));
}

#[test]
fn initials_do_not_change_the_sentence_prefix() {
    let mut model = Sentences::open(4, false).unwrap();
    let mut buf = [0; 1024];
    let first = model
        .decode("jintianxiawu", &mut buf)
        .next()
        .unwrap()
        .0
        .to_owned();
    for bad in ["bj", "hjbjxyz", "zzcc", "haj", "中国"] {
        assert!(model.initials(bad).is_none(), "{bad}");
    }
    assert_eq!(model.initials("srkl").as_deref(), Some("生日快乐"));
    assert_eq!(
        model.decode("jintianxiawu", &mut buf).next().unwrap().0,
        first
    );
}
