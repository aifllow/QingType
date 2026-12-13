use super::{
    field::Correction,
    han, head, lexicon, rx, tail, terms,
    words::{Cache, sensitive, validate},
};
use crate::config::{Settings, data, lock, read, write};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::File,
    hash::{BuildHasher, RandomState},
    io::Read,
    sync::LazyLock,
    time::Instant,
};

const FILE: &str = "word-habits.json";
const RESET: &str = ".learning-reset";
const LIMIT: usize = 64;
#[derive(Default, Serialize, Deserialize)]
struct Table {
    rows: Vec<(String, String, String, u8)>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    salt: String,
}
static SNAPSHOT: Cache<Table> = Cache::new();
fn scope<'a>(left: &'a str, right: &str) -> Option<&'a str> {
    let (l, r) = (tail(left, 32), head(right, 32));
    let near = format!("{l} {r}");
    if sensitive(&near)
        || private(&near)
        || rx!(r"变量|字段|参数|标识符|函数|文件名|项目名|应用名|仓库名|名字|叫做|命名|缩写|写作|误写成|不是|收货|住址|快递|订单|护照|患者").is_match(&near)
        || rx!(r#"(?i)[\x60“”‘’「」『』《》"@#_/\\=~$%+\[\]{}<>]|[a-z0-9]\.[a-z0-9]"#)
            .is_match(&near)
        || rx!(r"[a-zA-Z0-9.\-]$|(?:叫|是我朋友) *$").is_match(l)
        || rx!(r"^(?:[a-zA-Z0-9-]|\.[a-zA-Z0-9])").is_match(r)
    {
        return None;
    }
    let (l, r) = (l.trim_end(), r.trim_start());
    if rx!(r"^的?(输入法|应用|软件|系统|工具|浏览器|平台|版本|客户端|项目|模型|仓库|代码库)")
        .is_match(r)
    {
        return Some("tool");
    }
    let boundary = |c| "，。？！；、：,.:;?!\n".contains(c);
    let end = r.is_empty() || r.starts_with(boundary);
    if !end && !rx!(r"^(的|后|了|时|并|和|再|然后|还是|以后)").is_match(r) {
        return None;
    }
    if rx!(r"(安装|运行|测试|使用|升级|打开|下载|启动|切换到|卸载|部署|推送到|提交到|同步到)$")
        .is_match(l)
    {
        Some("tool")
    } else if rx!(r"(处理|排查|跟踪|上报|响应|触发|监听|订阅|捕获|调查|解决)$").is_match(l)
    {
        Some("task")
    } else if rx!(r"(会议|开会|出发|截止|预约|确定|安排|调整|修改|确认)$").is_match(l)
    {
        Some("plan")
    } else if rx!(r"(编辑|保存|导出|备份|上传|同步|查找|删除|发送|查看)$").is_match(l)
    {
        Some("file")
    } else if end && (l.is_empty() || l.ends_with(boundary)) {
        Some("standalone")
    } else if end {
        let adjacent = tail(l, 2);
        (adjacent.chars().count() == 2 && adjacent.chars().all(han)).then_some(adjacent)
    } else {
        None
    }
}
fn private(s: &str) -> bool {
    rx!(r"(?i)先生|女士|老师|同事|用户|联系|地址|收件人|发给|住在|名叫|叫做|名为|经理|编号|代码名|身份|昵称|姓名|工号|保密|签名|病人|就诊|客户|发票|收款|转账|病历|诊断|(?-u:\b)(?:id|pin|key|user|address|name|email|auth|password)(?-u:\b)").is_match(s)
}
fn valid(a: &str, b: &str) -> bool {
    if a == b || sensitive(a) || sensitive(b) || private(a) || private(b) {
        return false;
    }
    if a.is_ascii() {
        return a.len() <= 12
            && rx!(r"^[a-zA-Z]{3,12}$").is_match(b)
            && (a.eq_ignore_ascii_case(b)
                || b.bytes().any(|c| c.is_ascii_uppercase()) && terms::near(a, b));
    }
    let safe = |s: &str| {
        rx!(r"^[㐀-鿿]{2,5}$").is_match(s)
            && !rx!(r"[零〇一二三四五六七八九十百千万亿两你我他它她谁们的了吗请]|是否|需要|可以|同意|取消|确定|应该|保证|开启|关闭|打开|关机|禁止|允许|确认|删除|停止|保留|修改|放弃|接受|执行|发送").is_match(s)
    };
    a.chars().count() == b.chars().count() && safe(a) && safe(b) && validate("qy", b, a).is_ok()
}
fn available(a: &str, b: &str, protected: &[&str]) -> bool {
    if a.is_ascii() {
        let words = lexicon::current();
        if words.canonical(b) != Some(b) || words.canonical(a).is_some_and(|name| name != b) {
            return false;
        }
    }
    if protected.is_empty() {
        return true;
    }
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    !protected.iter().any(|w| {
        let w = w.to_ascii_lowercase();
        w.contains(&a) || w.contains(&b) || a.contains(&w) || b.contains(&w)
    })
}
fn load() -> Result<Table, String> {
    let t: Table = read(&data().join(FILE)).map_err(|e| e.to_string())?;
    if !t.salt.is_empty() && !glib::uuid_string_is_valid(&t.salt)
        || t.rows.len() > LIMIT
        || t.rows.iter().any(|(a, b, k, n)| {
            !valid(a, b)
                || !(2..=8).contains(n)
                || !(matches!(k.as_str(), "task" | "tool" | "file" | "plan" | "standalone")
                    || !t.salt.is_empty() && rx!(r"^:[a-f0-9]{32}$").is_match(k))
        })
    {
        return Err("无法读取共享词".into());
    }
    Ok(t)
}
pub fn habits() -> Vec<(String, String)> {
    load()
        .unwrap_or_default()
        .rows
        .into_iter()
        .map(|(a, b, ..)| (a, b))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
fn edit(epoch: Option<&str>, f: impl FnOnce(&mut Table)) -> Result<(), String> {
    let _lock = lock().map_err(|e| e.to_string())?;
    let reset = data().join(RESET);
    if let Some(expected) = epoch {
        if read::<String>(&reset).map_err(|e| e.to_string())? != expected
            || !Settings::load().shared()
        {
            return Ok(());
        }
    } else {
        write(&reset, &glib::uuid_string_random().as_str()).map_err(|e| e.to_string())?;
    }
    let mut t = load()?;
    f(&mut t);
    if !t.rows.iter().any(|row| row.2.starts_with(':')) {
        t.salt.clear();
    }
    let path = data().join(FILE);
    if t.rows.is_empty() {
        if let Err(err) = std::fs::remove_file(path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err(err.to_string());
        }
    } else {
        write(&path, &t).map_err(|e| e.to_string())?;
    }
    SNAPSHOT.clear();
    Ok(())
}
pub fn clear_habits() -> Result<(), String> {
    edit(None, |t| t.rows.clear())
}
pub fn forget_habit(a: &str, b: &str) -> Result<(), String> {
    edit(None, |t| {
        t.rows
            .retain(|(x, y, ..)| !x.eq_ignore_ascii_case(a) || y != b)
    })
}
fn snapshot() -> std::sync::Arc<Table> {
    SNAPSHOT.get(|| load().unwrap_or_default())
}

pub(super) fn protected_spellings() -> Vec<String> {
    snapshot()
        .rows
        .iter()
        .filter(|(word, ..)| word.is_ascii())
        .map(|(word, ..)| word.clone())
        .collect()
}

pub(crate) fn preferred(
    heard: &str,
    left: &str,
    right: &str,
    protected: &[&str],
) -> Option<(String, u8)> {
    let t = snapshot();
    if !t.rows.iter().any(|(a, ..)| a.eq_ignore_ascii_case(heard)) {
        return None;
    }
    let key = t.key(scope(left, right)?);
    let (_, target, _, score) = t.rows.iter().find(|(a, b, k, _)| {
        a.eq_ignore_ascii_case(heard) && b != heard && k == &key && available(a, b, protected)
    })?;
    Some((target.clone(), *score))
}

pub(super) fn apply(s: &str, left: &str, right: &str, protected: &[&str], spoken: bool) -> String {
    let t = snapshot();
    let mut changes: Vec<_> = vec![];
    for (a, b, kind, score) in &t.rows {
        if spoken && a.is_ascii() || !s.contains(a) || !available(a, b, protected) {
            continue;
        }
        for (i, _) in s.match_indices(a) {
            let end = i + a.len();
            let l = format!("{}{}", tail(left, 32), tail(&s[..i], 32));
            let r = format!("{}{}", head(&s[end..], 32), head(right, 32));
            if scope(&l, &r).is_some_and(|tag| t.key(tag) == *kind) {
                changes.push((*score, a.len(), i, end, b))
            }
        }
    }
    changes.sort_unstable_by(|a, b| b.cmp(a));
    let mut accepted = BTreeMap::new();
    for (_, _, start, end, b) in changes {
        if accepted
            .range(..end)
            .next_back()
            .is_none_or(|(_, (j, _))| *j <= start)
        {
            accepted.insert(start, (end, b));
        }
    }
    let mut value = s.to_owned();
    for (start, (end, b)) in accepted.into_iter().rev() {
        value.replace_range(start..end, b);
    }
    value
}
fn compatible(a: &str, b: &str) -> bool {
    if a.is_ascii() {
        return true;
    }
    static TABLE: LazyLock<String> = LazyLock::new(|| {
        let mut s = String::new();
        if let Ok(file) = File::open("/usr/share/ibus-table/data/pinyin_table.txt.bz2") {
            let _ = bzip2::read::BzDecoder::new(file)
                .take(2 * 1024 * 1024)
                .read_to_string(&mut s);
        }
        s
    });
    fn sounds(c: char) -> Vec<&'static str> {
        TABLE
            .split_once(&format!("\n{c}\t"))
            .and_then(|(_, s)| s.split_once('\t'))
            .map_or_else(Vec::new, |(s, _)| {
                s.split_whitespace()
                    .map(|x| x.trim_end_matches(|c: char| c.is_ascii_digit()))
                    .collect()
            })
    }
    a.chars()
        .zip(b.chars())
        .all(|(a, b)| a == b || sounds(a).iter().any(|s| sounds(b).contains(s)))
}
struct Change {
    old: String,
    new: String,
    kind: String,
    undo: bool,
    known: bool,
}

static LOCAL_SALT: LazyLock<String> = LazyLock::new(|| glib::uuid_string_random().to_string());

impl Table {
    fn key(&self, tag: &str) -> String {
        if tag.is_ascii() {
            return tag.to_owned();
        }
        use blake2::{Blake2b, Digest, digest::consts::U16};
        let salt = if self.salt.is_empty() {
            &*LOCAL_SALT
        } else {
            &self.salt
        };
        let hash = Blake2b::<U16>::new()
            .chain_update(salt)
            .chain_update(tag)
            .finalize();
        format!(":{hash:x}")
    }

    fn merge(&mut self, change: Change) {
        let Change {
            old,
            new,
            kind,
            undo,
            known,
        } = change;
        if undo {
            self.rows
                .retain(|(a, b, k, _)| !a.eq_ignore_ascii_case(&new) || b != &old || k != &kind);
        } else if let Some(i) = self
            .rows
            .iter()
            .position(|(a, _, k, _)| a.eq_ignore_ascii_case(&old) && k == &kind)
        {
            let (_, target, _, count) = &mut self.rows[i];
            if target == &new {
                *count = (*count + 2).min(8)
            } else if *count > 2 {
                *count -= 2
            } else {
                self.rows.remove(i);
            }
        } else if !known
            && !self
                .rows
                .iter()
                .any(|(a, _, k, _)| a.eq_ignore_ascii_case(&new) && k == &kind)
        {
            if self.rows.len() == LIMIT
                && let Some((i, _)) = self.rows.iter().enumerate().min_by_key(|(_, row)| row.3)
            {
                self.rows.remove(i);
            }
            if kind.starts_with(':') && self.salt.is_empty() {
                self.salt.clone_from(&LOCAL_SALT);
            }
            self.rows.push((old, new, kind, 2))
        }
    }
}

#[derive(Default)]
pub struct Learner {
    epoch: String,
    salt: RandomState,
    votes: HashMap<u64, Instant>,
    ready: Vec<Change>,
}
impl Learner {
    pub fn sync(&mut self) {
        let epoch = read::<String>(&data().join(RESET));
        if epoch.as_ref().ok() != Some(&self.epoch) {
            self.epoch = epoch.unwrap_or_default();
            self.ready.clear();
            self.votes.clear();
            SNAPSHOT.clear();
        }
    }

    pub fn pending(&self) -> bool {
        !self.ready.is_empty()
    }

    pub fn flush(&mut self) {
        let epoch = self.epoch.clone();
        let mut batch = std::mem::take(&mut self.ready);
        let guard = crate::install::session::SaveGuard::start();
        let _ = std::thread::Builder::new()
            .name("选词".into())
            .spawn(move || {
                let _saving = guard;
                batch.retain(|c| compatible(&c.old, &c.new));
                if !batch.is_empty() {
                    let _ = edit(Some(&epoch), |table| {
                        for change in batch {
                            table.merge(change)
                        }
                    });
                }
            });
    }

    pub fn observe(&mut self, proof: Correction, prefs: &Settings) {
        if !prefs.shared() {
            self.votes.clear();
            self.ready.clear();
            return;
        }
        let Correction {
            mut old,
            mut new,
            mut before,
            mut after,
        } = proof;
        if old == new {
            return;
        }
        if !old.is_ascii()
            && let Some(a) = terms::english().find(&old)
            && let Some(b) = terms::english().find(&new)
            && old[..a.start()].trim_end() == new[..b.start()].trim_end()
            && old[a.end()..].trim_start() == new[b.end()..].trim_start()
        {
            before.push_str(&old[..a.start()]);
            after.insert_str(0, &old[a.end()..]);
            old = a.as_str().into();
            new = b.as_str().into();
        } else if old.len() == new.len()
            && old
                .chars()
                .chain(new.chars())
                .all(|c| han(c) && c.len_utf8() == 3)
        {
            let diff: Vec<_> = old
                .char_indices()
                .zip(new.chars())
                .filter_map(|((i, a), b)| (a != b).then_some(i))
                .collect();
            let (mut i, mut j) = (diff[0], diff.last().unwrap() + 3);
            if j - i == 3 {
                if i >= 3
                    && scope(
                        &format!("{before}{}", &old[..i - 3]),
                        &format!("{}{after}", &old[j..]),
                    )
                    .is_some()
                {
                    i -= 3
                } else if j < old.len() {
                    j += 3
                }
            }
            before.push_str(&old[..i]);
            after.insert_str(0, &old[j..]);
            old = old[i..j].into();
            new = new[i..j].into();
        }
        let Some(tag) = scope(&before, &after) else {
            return;
        };
        let manual = super::words::snapshot();
        let protected = super::protected(prefs, &manual);
        let permitted = |a, b| valid(a, b) && available(a, b, &protected);
        let forward = permitted(&old, &new);
        if !forward && !permitted(&new, &old) {
            return;
        }
        self.sync();
        let snapshot = snapshot();
        let kind = snapshot.key(tag);
        self.votes.retain(|_, t| t.elapsed().as_secs() < 600);
        let vote = |a: &str, b: &str| self.salt.hash_one((a.to_ascii_lowercase(), b, &kind));
        self.votes.remove(&vote(&new, &old));
        let key = vote(&old, &new);
        self.ready
            .retain(|c| c.kind != kind || !c.old.eq_ignore_ascii_case(&new) || c.new != old);
        let undo = snapshot
            .rows
            .iter()
            .any(|(a, b, k, _)| a.eq_ignore_ascii_case(&new) && b == &old && k == &kind);
        if !undo && (!forward || self.votes.remove(&key).is_none()) {
            if self.votes.len() >= LIMIT {
                self.votes.clear()
            }
            if forward {
                self.votes.insert(key, Instant::now());
            }
            return;
        }
        let known = snapshot
            .rows
            .iter()
            .any(|(a, _, k, _)| a.eq_ignore_ascii_case(&old) && k == &kind);
        if self.ready.len() == LIMIT {
            self.ready.remove(0);
        }
        self.ready.push(Change {
            old,
            new,
            kind,
            undo,
            known,
        });
    }
}
#[test]
fn scopes() {
    assert_eq!(scope("请处理", "。"), Some("task"));
    assert_eq!(scope("查看", " 的仓库"), Some("tool"));
    assert_eq!(scope("会议", ""), Some("plan"));
    assert_eq!(scope("密码是处理", ""), None);
    assert!(!valid("同意", "统一"));
    assert!(valid("Pythn", "Python"));
    assert!(valid("ktHub", "GitHub"));
    assert!(!valid("wold", "world"));
    assert!(!valid("user", "Uber"));
    if std::path::Path::new("/usr/share/ibus-table/data/pinyin_table.txt.bz2").exists() {
        assert!(compatible("时间", "事件"));
        assert!(compatible("青岩", "轻言"));
        assert!(!compatible("开门", "关门"));
    }
}

#[test]
fn competing_corrections() {
    let mut t = Table::default();
    let vote = |new: &str| Change {
        old: "时间".into(),
        new: new.into(),
        kind: "task".into(),
        undo: false,
        known: false,
    };
    t.merge(vote("事件"));
    t.merge(vote("事件"));
    t.merge(vote("实践"));
    assert_eq!(t.rows[0].1, "事件");
    assert_eq!(t.rows[0].3, 2);
    t.merge(vote("实践"));
    assert!(t.rows.is_empty());
    t.merge(vote("实践"));
    assert_eq!(t.rows[0].1, "实践");
}
