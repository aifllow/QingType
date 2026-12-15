use super::{han, head, rx, tail};
use crate::config::{Settings, data, lock, read, write};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Instant,
};
pub(super) type Pairs = BTreeMap<String, String>;
const FILE: &str = "voice-corrections.json";
pub fn sensitive(s: &str) -> bool {
    rx!(r"(?i)密码|密保|口令|验证码|校验码|动态码|安全码|支付码|密钥|私钥|秘钥|助记词|令牌|身份证|家庭地址|收货地址|证件|护照|银行卡|信用卡|卡号|账户|账号|帐号|电话|手机|号码|微信号|联系方式|住址|地址[是为]|邮箱|\d{4}|[零〇一二三四五六七八九两幺壹贰叁肆伍陆柒捌玖]{4}|password|passcode|secret|token|api ?key").is_match(s)
}
pub fn validate(code: &str, name: &str, alias: &str) -> Result<(), String> {
    if !rx!(r"^[a-z]{2,32}$").is_match(code) {
        return Err("简码用 2–32 个小写字母".into());
    }
    for word in [name, alias]
        .into_iter()
        .take(if alias.is_empty() { 1 } else { 2 })
    {
        if !(2..=24).contains(&word.chars().count())
            || !rx!(r"^[a-zA-Z㐀-鿿][a-zA-Z㐀-鿿0-9]*(?: [a-zA-Z㐀-鿿0-9]+)*$").is_match(word)
            || word.chars().filter(|c| c.is_alphabetic()).count() < 2
        {
            return Err("请用 2–24 个汉字、字母或数字".into());
        }
        if rx!(r"(?i)不|别|没|无|勿|未|禁止|拒绝|取消|允许|同意|授权|昨天|今天|明天|后天|前天|早上|上午|下午|晚上|中午|凌晨|今晚|明早|周[一二三四五六日天]|星期|上周|下周|本周|[零〇一二三四五六七八九十两\d][点分秒月日号年时]|(?-u:\b)(?:no|not|never|without|today|tomorrow|yesterday|am|pm)(?-u:\b)").is_match(word){return Err("请避开时间、否定和授权词".into())}
    }
    if !alias.is_empty() {
        if alias.is_ascii() && alias.bytes().filter(u8::is_ascii_alphabetic).count() < 3 {
            return Err("英文误认至少 3 个字母".into());
        }
        let numbers =
            rx!(r"\d+|[零〇一二三四五六七八九十百千万亿两]{2,}|[零〇一二三四五六七八九两]");
        if numbers
            .find_iter(name)
            .map(|m| m.as_str())
            .ne(numbers.find_iter(alias).map(|m| m.as_str()))
        {
            return Err("两处数字要一致".into());
        }
    }
    Ok(())
}
fn check(a: &str, b: &str) -> Result<(), String> {
    if a == b || a.chars().count() > 12 || b.chars().count() > 12 || sensitive(a) || sensitive(b) {
        return Err("请填写两个不同的短词，避开隐私信息".into());
    }
    validate("qy", b, a)?;
    if a.is_empty() {
        return Err("请填写误听词".into());
    }
    Ok(())
}
fn load() -> Result<Pairs, String> {
    let words: Pairs = read(&data().join(FILE)).map_err(|e| e.to_string())?;
    if words.len() > 64 {
        return Err("最多保存 64 项".into());
    }
    for (a, b) in &words {
        check(a, b)?
    }
    Ok(words)
}
pub fn corrections() -> Pairs {
    load().unwrap_or_default()
}
pub(super) struct Cache<T>(Mutex<Option<(Instant, Arc<T>)>>);
impl<T> Cache<T> {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }
    pub fn clear(&self) {
        self.0.lock().unwrap().take();
    }
    pub fn get(&self, load: impl FnOnce() -> T) -> Arc<T> {
        let mut val = self.0.lock().unwrap();
        if let Some((stamp, old)) = &*val
            && stamp.elapsed().as_millis() < 750
        {
            return old.clone();
        }
        let result = Arc::new(load());
        *val = Some((Instant::now(), result.clone()));
        result
    }
}
static SNAPSHOT: Cache<Pairs> = Cache::new();
pub(super) fn snapshot() -> Arc<Pairs> {
    SNAPSHOT.get(corrections)
}

fn edit(change: impl FnOnce(&mut Pairs) -> Result<(), String>) -> Result<(), String> {
    let _lock = lock().map_err(|e| e.to_string())?;
    let mut entries = load()?;
    change(&mut entries)?;
    write(&data().join(FILE), &entries).map_err(|e| e.to_string())
}
pub fn forget(heard: &str) -> Result<(), String> {
    edit(|m| {
        m.remove(heard);
        Ok(())
    })
}
pub fn remember(heard: &str, wanted: &str) -> Result<(), String> {
    check(heard, wanted)?;
    let pair = Pairs::from([(heard.to_owned(), wanted.to_owned())]);
    crate::samples::prune(false);
    let found = crate::samples::entries().iter().any(|p| {
        let path = p.join("result.json");
        if path.is_symlink() {
            return false;
        }
        let r: serde_json::Value = read(&path).unwrap_or_default();
        ["asr", "preview"]
            .iter()
            .filter_map(|k| r[*k].as_str())
            .any(|s| s.contains(heard) && apply(s, &Settings::default(), &pair, "", "") != s)
    });
    if !found {
        return Err("请填写已保存样本中的完整误听词".into());
    }
    edit(|m| {
        if m.len() >= 64 {
            return Err("最多保存 64 项".into());
        }
        let settings = Settings::load();
        if m.iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .chain(
                settings
                    .glossary
                    .values()
                    .map(|e| (e.alias.as_str(), e.name.as_str())),
            )
            .any(|(a, b)| {
                a.eq_ignore_ascii_case(heard)
                    || a.eq_ignore_ascii_case(wanted)
                    || b.eq_ignore_ascii_case(heard)
            })
        {
            return Err("与已有纠错词或专名冲突".into());
        }
        m.extend(pair);
        Ok(())
    })
}
pub(super) fn apply(text: &str, p: &Settings, manual: &Pairs, before: &str, after: &str) -> String {
    if manual.is_empty() && p.glossary.is_empty() {
        return text.into();
    }
    let entries = manual
        .iter()
        .chain(p.glossary.values().map(|v| (&v.alias, &v.name)));
    let mut terms = BTreeMap::new();
    for (a, b) in entries.clone().filter(|(a, _)| !a.is_empty()) {
        terms
            .entry(a.to_ascii_lowercase())
            .and_modify(|v| {
                if *v != Some(b) {
                    *v = None
                }
            })
            .or_insert(Some(b));
    }
    for (_, name) in entries {
        terms.insert(name.to_ascii_lowercase(), Some(name));
    }
    let mut out = String::new();
    let mut offset = 0;
    let lowered = text.to_ascii_lowercase();
    let before = tail(before, 48);
    let context = format!("{before}{text}{}", head(after, 20));
    for (i, _) in text.char_indices() {
        if i < offset {
            continue;
        }
        let Some((key, target)) = terms
            .iter()
            .filter(|(key, _)| lowered[i..].starts_with(*key))
            .max_by_key(|(k, _)| k.len())
        else {
            continue;
        };
        let end = i + key.len();
        let source = &text[i..end];
        out.push_str(&text[offset..i]);
        offset = end;
        let Some(name) = target.filter(|name| *name != source) else {
            out.push_str(source);
            continue;
        };
        let left = &context[..before.len() + i];
        let right = head(&context[before.len() + end..], 20);
        let short = source.chars().count() == 2;
        let follows =
            rx!(r"^(?:输入法|应用|软件|系统|版本|项目|公司|团队|同学|老师|先生|女士|[的说里中])")
                .is_match(right);
        let leads =
            rx!(r"(?:打开|安装|运行|下载|测试|试试|启动|更新|联系|告诉|[用给叫和跟在对向让把的])$")
                .is_match(left);
        let blocked = rx!(r"[A-Za-z0-9_@#./\\~+%&$=:\-]$").is_match(left)
            || rx!(r"^(?:[A-Za-z0-9_@#/\\~+%&$=:\-]|\.[A-Za-z0-9_])").is_match(right)
            || super::terms::literal_parts(left, right)
            || short
                && (name.eq_ignore_ascii_case(source)
                    || right.starts_with(han)
                        && !follows
                        && (manual.contains_key(source) || left.ends_with(han) && !leads));
        out.push_str(if blocked { source } else { name })
    }
    out.push_str(&text[offset..]);
    out
}
#[test]
fn aliases() {
    let words = Pairs::from([("青年".into(), "轻言".into())]);
    for (l, r, expected) in [
        ("他是", "志愿者", "青年"),
        ("试试", "输入法", "轻言"),
        ("", "_id", "青年"),
    ] {
        assert_eq!(apply("青年", &Settings::default(), &words, l, r), expected)
    }
    assert!(validate("nd", "NeoDesk", "尼欧桌面").is_ok());
    assert!(validate("nd", "NeoDesk", "不同意").is_err());
}

#[test]
fn personal_names_respect_literal_spans() {
    let mut p = Settings::default();
    p.glossary.insert(
        "nd".into(),
        crate::config::Entry {
            name: "NeoDesk".into(),
            alias: "NioDesk".into(),
        },
    );
    let manual = Pairs::from([("Pythn".into(), "Python".into())]);
    let fix = |s, left, right| apply(s, &p, &manual, left, right);
    let heard = "用 niodesk 打开 `neodesk`，把「Pythn 脚本」发到 neodesk。";
    let wanted = "用 NeoDesk 打开 `neodesk`，把「Pythn 脚本」发到 NeoDesk。";
    assert_eq!(fix(heard, "", ""), wanted);
    assert_eq!(fix(wanted, "", ""), wanted);
    assert_eq!(fix("Pythn 脚本", "", ""), "Python 脚本");
    for (heard, left, right) in [
        ("neodesk", "仓库名为 ", ""),
        ("NioDesk", "", " 这个词不要改"),
        ("Pythn", "变量名是 ", ""),
        ("NioDesk", "「原文 ", " 保留」"),
        ("账号是 neodesk", "", ""),
        ("请不要把 NioDesk 识别成 neodesk", "", ""),
        ("请保留 NioDesk", "", ""),
        ("请不要改 NioDesk", "", ""),
        ("请原样写 NioDesk", "", ""),
        ("别改 NioDesk", "", ""),
        ("原文是 NioDesk", "", ""),
    ] {
        assert_eq!(fix(heard, left, right), heard);
    }
}
