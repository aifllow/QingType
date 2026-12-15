use super::{Arc, Model, POOL, anchor, candidates, finite, valid, valid_frames, within};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, BufRead, Write},
};

type Error = Box<dyn std::error::Error>;

fn key(a: &Arc) -> (&str, u32, u32) {
    (&a.0, a.1, a.2)
}

fn context(
    pool: &[Arc],
    mut original: Vec<Arc>,
    keep: &[usize],
) -> Result<(Vec<Arc>, Vec<usize>), Error> {
    let indices: HashMap<_, _> = pool.iter().enumerate().map(|(i, a)| (key(a), i)).collect();
    let mut positions = vec![None; pool.len()];
    for (j, a) in original.iter().enumerate() {
        let i = *indices.get(&key(a)).ok_or("上下文含有图外候选")?;
        positions[i] = Some(j);
    }
    if pool
        .iter()
        .enumerate()
        .any(|(i, a)| anchor(&a.0) && positions[i].is_none())
    {
        return Err("两张图的中文或数字位置不一致".into());
    }

    let queries = keep
        .iter()
        .map(|&i| {
            positions[i].unwrap_or_else(|| {
                original.push(pool[i].clone());
                original.len() - 1
            })
        })
        .collect();
    Ok((original, queries))
}

// Keep the original frame order, including ties in probability.
fn pairs(pool: &[Arc], keep: &[usize], scores: &[f32]) -> Vec<usize> {
    let mut groups = HashMap::<_, Vec<usize>>::new();
    let mut chosen = Vec::new();
    for (i, &j) in keep.iter().enumerate() {
        let a = &pool[j];
        if anchor(&a.0) {
            chosen.push(i)
        } else {
            groups.entry(a.1).or_default().push(i);
        }
    }
    for mut group in groups.into_values() {
        group.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        chosen.extend(group.into_iter().take(2));
    }
    chosen.sort_unstable();
    chosen
}

struct Decoder {
    gate: Model,
    joint: Model,
}

impl Decoder {
    fn load(gate: String, joint: String) -> Result<Self, Error> {
        let load = |path| {
            serde_json::from_reader::<_, Model>(io::BufReader::new(File::open(path)?))
                .map_err(Error::from)
        };
        let gate = load(gate)?;
        let joint = load(joint)?;
        if !gate.valid() || gate.acoustic.is_some() || !joint.valid() || joint.acoustic.is_none() {
            return Err("初筛与声学模型不匹配".into());
        }
        Ok(Self { gate, joint })
    }

    fn decode(
        &self,
        pool: &[Arc],
        original: Vec<Arc>,
        frames: &[Vec<f32>],
    ) -> Result<Vec<super::draft::Node>, Error> {
        if !within(pool, POOL) || !valid(&original) || !valid_frames(pool, frames) {
            return Err("候选、上下文与声学帧不匹配".into());
        }
        let keep = candidates(&self.gate, pool, 0.10)?;
        let keys = 0..original.len();
        let (memory, queries) = context(pool, original, &keep)?;
        if !queries.is_empty() && keys.is_empty() {
            return Err("缺少注意力上下文".into());
        }
        let scores = self.joint.batch(&memory, frames, queries.into_iter(), keys);
        if !finite(&scores) {
            return Err("候选分数无效".into());
        }
        let result: Vec<_> = pairs(pool, &keep, &scores)
            .into_iter()
            .map(|i| {
                let Arc(w, l, r, x) = &pool[keep[i]];
                (w.clone(), *l, *r, scores[i], x.clone())
            })
            .collect();
        Ok(result)
    }
}

#[derive(serde::Deserialize)]
struct Chunk {
    id: String,
    offset: usize,
    last: bool,
    text: String,
    pool: Vec<Arc>,
    graph: Vec<Arc>,
    frames: Vec<Vec<f32>>,
}

#[derive(Default)]
struct Stream {
    seen: HashSet<String>,
    id: Option<String>,
    frames: Vec<Vec<f32>>,
}

impl Stream {
    fn finish(&mut self) {
        self.frames.clear();
        self.id = None;
    }

    fn append(&mut self, id: &str, offset: usize, frames: Vec<Vec<f32>>) -> Result<(), Error> {
        if id.trim().is_empty()
            || self.id.as_deref().is_some_and(|prev| prev != id)
            || self.frames.len() != offset
            || frames.is_empty()
            || frames.len() > super::MAX_FRAMES - offset
        {
            return Err("声学帧中断或重复".into());
        }
        if self.id.is_none() {
            if !self.seen.insert(id.to_owned()) {
                return Err("重复的语音编号".into());
            }
            self.id = Some(id.to_owned());
        }
        self.frames.extend(frames);
        Ok(())
    }
}

pub(super) fn stream(local: bool, args: impl Iterator<Item = String>) -> Result<(), Error> {
    let [gate, joint]: [String; 2] = args
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "用法  voice_path --stream gate.json joint.json < chunks")?;
    let decoder = Decoder::load(gate, joint)?;
    let known = super::draft::dictionary()?;
    let mut stream = Stream::default();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let c: Chunk = serde_json::from_str(&line?)?;
        stream.append(&c.id, c.offset, c.frames)?;
        let nodes = decoder.decode(&c.pool, c.graph, &stream.frames)?;
        let text = super::draft::compose(&c.text, nodes, &known, local)?;
        serde_json::to_writer(&mut out, &(c.id, stream.frames.len(), c.last, text))?;
        writeln!(out)?;
        out.flush()?;
        if c.last {
            stream.finish();
        }
    }
    if stream.id.is_some() {
        return Err("缺少末段声学帧".into());
    }
    Ok(())
}

pub(super) fn run(args: impl Iterator<Item = String>) -> Result<(), Error> {
    let [gate, joint, original, frames]: [String; 4] = args
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "用法  voice_path --pairs gate.json joint.json graph frames < pool")?;
    let decoder = Decoder::load(gate, joint)?;
    let lines = |p| File::open(p).map(|f| io::BufReader::new(f).lines());
    let mut seen = HashSet::new();
    let mut graphs = lines(original)?;
    let mut hidden = lines(frames)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let (id, pool): (String, Vec<Arc>) = serde_json::from_str(&line?)?;
        let (key, original): (String, Vec<Arc>) =
            serde_json::from_str(&graphs.next().ok_or("缺少上下文图")??)?;
        let (frame_id, frames): (String, Vec<Vec<f32>>) =
            serde_json::from_str(&hidden.next().ok_or("缺少声学特征")??)?;
        if id.trim().is_empty() || id != key || id != frame_id || !seen.insert(key) {
            return Err("候选、上下文与声学帧不匹配".into());
        }
        let result = decoder.decode(&pool, original, &frames)?;
        serde_json::to_writer(&mut out, &(id, result))?;
        writeln!(out)?;
        out.flush()?;
    }
    if graphs.next().is_some() || hidden.next().is_some() {
        return Err("存在多余的图或帧".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{super::tests::arc, *};

    #[test]
    fn committed_frames_cannot_be_replayed_or_spliced() {
        let mut stream = Stream::default();
        let chunk = || vec![vec![0.; super::super::CHANNELS]];
        assert!(stream.append("", 0, chunk()).is_err());
        stream.append("a", 0, chunk()).unwrap();
        assert!(stream.append("b", 1, chunk()).is_err());
        assert!(stream.append("a", 0, chunk()).is_err());
        assert!(stream.append("a", 2, chunk()).is_err());
        assert!(stream.append("a", 1, vec![]).is_err());
        assert!(
            stream
                .append("a", 1, vec![vec![]; super::super::MAX_FRAMES])
                .is_err()
        );
        stream.append("a", 1, chunk()).unwrap();
        assert_eq!(stream.frames.len(), 2);
    }

    #[test]
    fn takes_two_per_start_in_frame_order_with_stable_ties() {
        let pool = [
            arc("go", 1, 1),
            arc("no", 1, 2),
            arc("好", 2, 2),
            arc("now", 1, 3),
            arc("on", 3, 3),
        ];
        let chosen = pairs(&pool, &[0, 1, 2, 3, 4], &[0.3, 0.3, 0., 0.7, 0.1]);
        assert_eq!(chosen, [0, 2, 3, 4]);
    }

    #[test]
    fn new_queries_cannot_move_the_context_or_replace_anchors() {
        let pool = [arc("go", 0, 1), arc("no", 0, 2), arc("不", 3, 3)];
        let (memory, q) = context(&pool, pool[1..].to_vec(), &[0, 1, 2]).unwrap();
        assert_eq!(q, [2, 0, 1]);
        assert_eq!(memory[0].0, "no");
        assert!(context(&pool, pool[..2].to_vec(), &[0]).is_err());
        assert!(context(&pool, vec![arc("去", 3, 3)], &[]).is_err());
    }
}
