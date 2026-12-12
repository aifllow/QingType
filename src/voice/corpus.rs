use super::{Message, join, repair};
use crate::{
    config::Settings,
    text::{
        self,
        rank::{Decision, Model},
    },
};
use std::io::{self, BufRead};

#[derive(Default, Clone)]
pub struct Sample {
    pub raw: String,
    pub draft: String,
    pub decisions: Vec<Decision>,
}

impl Sample {
    pub fn read(input: &mut impl BufRead, prefs: &Settings) -> io::Result<Self> {
        let mut sample = Self::default();
        let mut forced = false;
        for line in input.lines() {
            match serde_json::from_str(&line?)? {
                Message::Segment { mut part, .. } => {
                    if forced && sample.draft.ends_with('。') {
                        sample.draft.pop();
                    }
                    forced = part.forced;
                    let alternatives = part.candidates(prefs);
                    sample.raw = join(sample.raw, &part.raw);
                    sample.draft = join(sample.draft, &part.prepared);
                    let offset = sample.draft.len() - part.prepared.len();
                    for mut d in alternatives {
                        d.range.start += offset;
                        d.range.end += offset;
                        sample.decisions.push(d);
                    }
                }
                Message::Done(..) => return Ok(sample),
                _ => {}
            }
        }
        Err(io::Error::other("识别结果不完整"))
    }

    pub fn result(&self, model: Option<&Model>, prefs: &Settings) -> String {
        let mut draft = self.draft.clone();
        if let Some(m) = model {
            m.rewrite(&mut draft, &self.decisions);
        }
        Self::finish(&draft, prefs)
    }

    pub fn finish(draft: &str, prefs: &Settings) -> String {
        text::smart(&repair(draft), prefs, "", "")
    }
}
