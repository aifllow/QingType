mod net;
mod train;

use net::*;
use sherpa_onnx::{OfflinePunctuation, OfflinePunctuationConfig};
use std::{
    env,
    fs::File,
    io::{self, BufRead, BufReader, Read},
};

fn mark(c: char) -> usize {
    match c {
        '，' | '、' | ',' | '：' | '；' => 1,
        '。' | '！' => 2,
        '？' | '?' => 3,
        _ => 0,
    }
}

fn content(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().filter(|c| mark(*c) == 0 && !c.is_whitespace())
}

fn parse(s: &str) -> (Vec<usize>, Vec<usize>) {
    let mut ids = vec![0];
    let mut labels = vec![];
    for c in s.chars() {
        let m = mark(c);
        if m != 0 {
            if let Some(a) = labels.last_mut() {
                *a = m
            }
        } else if !c.is_whitespace() {
            ids.push(id(c));
            labels.push(0)
        }
    }
    ids.extend([0, 0]);
    (ids, labels)
}

fn load(path: &str) -> io::Result<Model> {
    let mut model = Model::empty();
    let mut reader = BufReader::new(File::open(path)?);
    for v in model.params() {
        let mut bytes = [0; 4];
        reader.read_exact(&mut bytes)?;
        *v = f32::from_le_bytes(bytes);
        if !v.is_finite() {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    if !reader.fill_buf()?.is_empty() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(model)
}

fn han(c: char) -> bool {
    ('一'..='鿿').contains(&c)
}

fn joins(left: &str, right: &str) -> bool {
    left.ends_with(han)
        && right.starts_with(han)
        && !((right.ends_with("吧。") || right.ends_with("呀。"))
            && ["咱们", "我们", "你们", "大家", "要不"]
                .iter()
                .any(|w| right.starts_with(w)))
        && !left.ends_with([
            '了', '吧', '呢', '吗', '啊', '呀', '啦', '的', '行', '好', '对', '不', '完',
        ])
        && ![
            "请", "不要", "别", "并非", "谢谢", "注意", "我想", "然后", "所以", "另外", "但是",
            "不过", "可是", "这次",
        ]
        .iter()
        .any(|s| right.starts_with(s))
}

fn direct(s: &str) -> bool {
    ![
        "问过",
        "询问",
        "问了",
        "提到",
        "讨论",
        "解释",
        "想知道",
        "不清楚",
        "取决于",
        "告诉",
        "没有关系",
        "不确定",
        "不知道",
    ]
    .iter()
    .any(|w| s.contains(w))
}

fn teacher(path: &str) -> io::Result<OfflinePunctuation> {
    let mut config = OfflinePunctuationConfig::default();
    config.model.ct_transformer = Some(path.to_owned());
    OfflinePunctuation::create(&config).ok_or_else(|| io::Error::other("模型无法加载"))
}

fn label(ct: &OfflinePunctuation, s: &str) -> String {
    let line = s.replace(|c| mark(c) != 0, "");
    if line.trim().is_empty() {
        return String::new();
    }
    ct.add_punctuation(&line).unwrap_or_default()
}

fn suggest(s: &str, m: &Model, ct: Option<&OfflinePunctuation>) -> String {
    if !s.contains('。')
        || s.len() > 1024
        || s.chars().any(|c| {
            !(han(c) || c.is_ascii_alphanumeric() || matches!(c, ' ' | '，' | '。' | '？'))
        })
        || ["换行", "另起", "第一", "第二"]
            .iter()
            .any(|w| s.contains(w))
        || qingyan::text::sensitive(s)
    {
        return s.to_owned();
    }
    let votes = if let Some(ct) = ct {
        let t = label(ct, s);
        if !content(s).eq(content(&t)) {
            return s.to_owned();
        }
        Some(parse(&t).1)
    } else {
        None
    };
    let (ids, labels) = parse(s);
    let mut states = vec![Token::default(); labels.len()];
    m.forward(&ids, &mut states);
    let mut i = 0;
    let mut out = String::with_capacity(s.len());
    for (p, mut c) in s.char_indices() {
        if c == '。' && i > 0 {
            let left = &s[..p];
            let right = &s[p + c.len_utf8()..];
            let pr = states[i - 1].prob;
            match votes.as_ref().map(|v| v[i - 1]) {
                None if pr[0] >= 0.995 && joins(left, right) => continue,
                Some(0) if pr[0] >= 0.96 && joins(left, right) => continue,
                Some(1) if pr[1] >= 0.25 && pr[2] < 0.26 && joins(left, right) => c = '，',
                Some(3)
                    if right.is_empty() && left.ends_with(han) && pr[3] >= 0.42 && direct(left) =>
                {
                    c = '？'
                }
                _ => {}
            }
        }
        out.push(c);
        if mark(c) == 0 && c != ' ' {
            i += 1
        }
    }
    out
}

fn lines(mut map: impl FnMut(&str) -> String) -> io::Result<()> {
    for line in io::stdin().lock().lines() {
        let text = line?.replace("\\n", "\n");
        println!("{}", map(&text).replace('\n', "\\n"))
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, train, dev, teacher, out] if cmd == "fit" => train::fit(train, dev, teacher, out),
        [cmd, path] if cmd == "label" => {
            let ct = teacher(path)?;
            lines(|s| label(&ct, s))
        }
        [cmd, path, rest @ ..] if cmd == "apply" && rest.len() <= 1 => {
            let m = load(path)?;
            let ct = rest.first().map(|path| teacher(path)).transpose()?;
            lines(|s| qingyan::voice::repair(&suggest(s, &m, ct.as_ref())))
        }
        _ => Err(io::Error::other(
            "boundaries  fit TRAIN DEV LABELS PREFIX  |  label CT.onnx  |  apply MODEL.bin [CT.onnx]",
        )),
    }
}

#[test]
fn repairs_only_single_internal_stops() {
    let mut m = Model::empty();
    m.block.prior[0] = 20.;
    assert_eq!(suggest("明天再。讨论。", &m, None), "明天再讨论。");
    for s in [
        "。",
        "说完了。你呢？",
        "去。。看",
        "版本 2.0。别修改。",
        "去。 机场。",
        "“走。吧。”",
        "去。请稍等。",
        "第一。看资质。",
        "查。GitHub。",
        "换行。明天见。",
    ] {
        assert_eq!(suggest(s, &m, None), s);
    }
}

#[test]
fn protect_indirect_questions_and_separate_suggestions() {
    assert!(!direct("主任解释了为什么临时停课"));
    assert!(direct("你明天有空吗"));
    assert!(!joins("前面在修路", "咱们换条路吧。"));
    assert!(joins("下周才开始", "施工。"));
}

#[test]
fn rejects_malformed_weights() {
    let tmp = tempfile::NamedTempFile::new().unwrap();
    let path = tmp.path().to_str().unwrap();
    for n in [4, 512363, 512365] {
        tmp.as_file().set_len(n).unwrap();
        assert!(load(path).is_err());
    }
    std::fs::write(path, f32::NAN.to_le_bytes()).unwrap();
    tmp.as_file().set_len(512364).unwrap();
    assert!(load(path).is_err());
}
