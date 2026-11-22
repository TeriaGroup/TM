//! Parse the user's expression once. Alternatives are separated by an unquoted `|`.
use crate::measures::{Dimension, Metric, Number};
use tm_windows::details::{Group, Record};

#[derive(Default)]
pub(super) struct Query {
    arms: Vec<Vec<(bool, Term)>>,
    error: Option<String>,
}
#[derive(Clone, Copy)]
enum TextOp {
    Contains,
    Exact,
    Starts,
    Ends,
}
impl TextOp {
    fn hit(self, value: &str, pattern: &str) -> bool {
        if pattern.is_empty() {
            return false;
        }
        if value.is_ascii() && pattern.is_ascii() {
            let (v, q) = (value.as_bytes(), pattern.as_bytes());
            return match self {
                Self::Exact => v.eq_ignore_ascii_case(q),
                Self::Starts => v.get(..q.len()).is_some_and(|s| s.eq_ignore_ascii_case(q)),
                Self::Ends => v
                    .get(v.len().saturating_sub(q.len())..)
                    .is_some_and(|s| s.eq_ignore_ascii_case(q)),
                Self::Contains => v.windows(q.len()).any(|s| s.eq_ignore_ascii_case(q)),
            };
        }
        let v = value.to_lowercase();
        match self {
            Self::Contains => v.contains(pattern),
            Self::Starts => v.starts_with(pattern),
            Self::Ends => v.ends_with(pattern),
            Self::Exact => v == pattern,
        }
    }
}
#[derive(Clone, Copy)]
enum Comparison {
    Gt(Number),
    Lt(Number),
    Ge(Number),
    Le(Number),
    Eq(Number),
    Ne(Number),
    Between(Number, Number),
}
impl Comparison {
    fn matches(self, x: Number) -> bool {
        match self {
            Self::Gt(v) => x.compare(v).is_gt(),
            Self::Lt(v) => x.compare(v).is_lt(),
            Self::Ge(v) => x.compare(v).is_ge(),
            Self::Le(v) => x.compare(v).is_le(),
            Self::Eq(v) => x.compare(v).is_eq(),
            Self::Ne(v) => x.compare(v).is_ne(),
            Self::Between(a, b) => x.compare(a).is_ge() && x.compare(b).is_le(),
        }
    }
}
enum Term {
    Any(String),
    Name(TextOp, String),
    Dim(Dimension, TextOp, String),
    Adapter(TextOp, String),
    Id(&'static str, u32),
    Flag(String),
    Metric(Metric, Comparison),
    Available(bool, Availability),
}
enum Availability {
    Metric(Metric),
    Dim(Dimension),
    Identity,
}
impl Availability {
    fn find(s: &str) -> Option<Self> {
        Metric::find(s)
            .map(Self::Metric)
            .or_else(|| Dimension::find(s).map(Self::Dim))
            .or_else(|| (s == "identity").then_some(Self::Identity))
    }
    fn present(&self, r: &Record) -> bool {
        match self {
            Self::Metric(m) => m.read(r).is_some(),
            Self::Dim(d) => d.get(r).is_some(),
            Self::Identity => r.key.created_at.is_some(),
        }
    }
}
impl Term {
    fn parse(s: &str) -> Result<Self, String> {
        let Some(at) = s.find([':', '=', '<', '>', '!', '^', '$']) else {
            return Ok(Self::Any(s.into()));
        };
        let k = &s[..at];
        let rest = &s[at..];
        let Some(op) = ["!=", ">=", "<=", "^=", "$=", ":", ">", "<", "="]
            .into_iter()
            .find(|op| rest.starts_with(op))
        else {
            return Ok(Self::Any(s.into()));
        };
        let v = &rest[op.len()..];
        let bad = || k.to_owned();
        if let Some(m) = Metric::find(k) {
            let parse = |n: &str| m.scale().parse(n).ok_or_else(bad);
            let c = if op == ":"
                && let Some((a, b)) = v.split_once("..")
            {
                let (a, b) = (parse(a)?, parse(b)?);
                if a.compare(b).is_gt() {
                    return Err(bad());
                }
                Comparison::Between(a, b)
            } else {
                let n = parse(v)?;
                match op {
                    ">" => Comparison::Gt(n),
                    "<" => Comparison::Lt(n),
                    ">=" => Comparison::Ge(n),
                    "<=" => Comparison::Le(n),
                    "=" | ":" => Comparison::Eq(n),
                    "!=" => Comparison::Ne(n),
                    _ => return Err(bad()),
                }
            };
            return Ok(Self::Metric(m, c));
        }
        let text = match op {
            ":" => TextOp::Contains,
            "=" => TextOp::Exact,
            "^=" => TextOp::Starts,
            "$=" => TextOp::Ends,
            _ => return Ok(Self::Any(s.into())),
        };
        if matches!(k, "pid" | "session" | "parent") {
            if !matches!(op, ":" | "=") {
                return Err(bad());
            }
            let key = match k {
                "pid" => "pid",
                "parent" => "parent",
                _ => "session",
            };
            return Ok(Self::Id(key, v.parse().map_err(|_| bad())?));
        }
        match k {
            "has" | "missing" => Ok(Self::Available(
                k == "has",
                Availability::find(v).ok_or_else(bad)?,
            )),
            "state"
                if matches!(
                    v,
                    "eco"
                        | "readonly"
                        | "eco-off"
                        | "nettrace"
                        | "identified"
                        | "gpu-partial"
                        | "gpu-corrected"
                        | "gpu-rejected"
                        | "app"
                ) =>
            {
                Ok(Self::Flag(v.into()))
            }
            "state" => Err(bad()),
            "name" => Ok(Self::Name(text, v.into())),
            "adapter" => Ok(Self::Adapter(text, v.into())),
            _ if let Some(d) = Dimension::find(k) => {
                let mut v = v;
                if d == Dimension::Class {
                    v = match v {
                        "приложение" => "app",
                        "фон" => "background",
                        "система" => "windows",
                        s => s,
                    };
                }
                Ok(Self::Dim(
                    d,
                    if d == Dimension::Class {
                        TextOp::Exact
                    } else {
                        text
                    },
                    v.into(),
                ))
            }
            _ => Ok(Self::Any(s.into())),
        }
    }
    fn matches(&self, r: &Record) -> bool {
        match self {
            Self::Any(q) => {
                (q.bytes().all(|b| b.is_ascii_digit()) && r.key.pid.to_string().contains(q))
                    || [
                        r.name.as_str(),
                        &r.display_name,
                        &r.description,
                        &r.user,
                        &r.publisher,
                        r.path.as_deref().unwrap_or(""),
                        r.graphics.gpu.engine.as_deref().unwrap_or(""),
                    ]
                    .iter()
                    .any(|s| TextOp::Contains.hit(s, q))
            }
            Self::Name(op, q) => op.hit(&r.name, q) || op.hit(&r.display_name, q),
            Self::Dim(d, op, q) => d.get(r).is_some_and(|s| op.hit(&s, q)),
            Self::Adapter(op, q) => r
                .graphics
                .devices
                .values()
                .any(|d| op.hit(&d.info.model, q)),
            Self::Id(k, n) => match *k {
                "pid" => r.key.pid == *n,
                "parent" => r.parent == *n,
                _ => r.session == *n,
            },
            Self::Metric(m, c) => m.read(r).is_some_and(|n| c.matches(n)),
            Self::Available(expected, a) => a.present(r) == *expected,
            Self::Flag(flag) => match flag.as_str() {
                "eco" => r.efficiency == Some(true),
                "readonly" => r.observed_only,
                "eco-off" => r.efficiency == Some(false),
                "nettrace" => r.activity.network_trace,
                "identified" => r.key.created_at.is_some(),
                "gpu-partial" => r.graphics.gpu.partial.into_iter().any(|v| v),
                "gpu-corrected" => r.graphics.devices.iter().any(|(k, d)| {
                    matches!(k, tm_windows::performance::graphics::Slot::Gpu(_)) && d.corrected
                }),
                "gpu-rejected" => r.graphics.devices.iter().any(|(k, d)| {
                    matches!(k, tm_windows::performance::graphics::Slot::Gpu(_)) && d.rejected
                }),
                "app" => r.group == Group::App,
                _ => false,
            },
        }
    }
}
impl Query {
    pub fn new(text: &str) -> Self {
        let mut result = Self::default();
        if text.len() > 8192 {
            return Self {
                error: Some("запрос длиннее 8192 байт".into()),
                ..result
            };
        }
        if text.trim().is_empty() {
            return result;
        }
        let mut group = Vec::new();
        let mut word = String::new();
        let mut quoted = false;
        let flush = |word: &mut String, group: &mut Vec<(bool, Term)>| -> Result<(), String> {
            if !word.is_empty() {
                let s = std::mem::take(word).to_lowercase();
                let neg = s.starts_with('-') && s.len() > 1;
                group.push((neg, Term::parse(if neg { &s[1..] } else { &s })?));
            }
            Ok(())
        };
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '"' {
                if quoted && chars.peek() == Some(&'"') {
                    chars.next();
                    word.push('"');
                } else {
                    quoted = !quoted;
                }
                continue;
            }
            if !quoted && (ch.is_whitespace() || ch == '|') {
                if let Err(err) = flush(&mut word, &mut group) {
                    result.error = Some(err);
                    break;
                }
                if ch == '|' {
                    if group.is_empty() {
                        result.error = Some("|".into());
                        break;
                    }
                    result.arms.push(std::mem::take(&mut group));
                }
            } else {
                word.push(ch);
            }
        }
        if result.error.is_none() {
            result.error = flush(&mut word, &mut group)
                .err()
                .or_else(|| quoted.then(|| "кавычки".into()))
                .or_else(|| group.is_empty().then(|| "|".into()));
        }
        if !group.is_empty() {
            result.arms.push(group);
        }
        result
    }
    pub fn matches(&self, r: &Record) -> bool {
        self.error.is_none()
            && (self.arms.is_empty()
                || self
                    .arms
                    .iter()
                    .any(|arm| arm.iter().all(|(neg, t)| t.matches(r) != *neg)))
    }
    pub fn empty(&self) -> bool {
        self.error.is_none() && self.arms.is_empty()
    }
    pub fn exact_pid(&self) -> Option<u32> {
        if let [arm] = self.arms.as_slice()
            && let [(false, Term::Id("pid", pid))] = arm.as_slice()
            && self.error.is_none()
        {
            Some(*pid)
        } else {
            None
        }
    }
    pub fn invalid_field(&self) -> Option<&str> {
        self.error.as_deref()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::test_record;
    #[test]
    fn expressions_compose_phrases_units_alternatives_and_missing_measurements() {
        let mut r = test_record(101, 500, 99);
        r.threads = 4;
        r.cpu = Some(0.);
        r.memory = Some(1 << 30);
        r.name = "Render.EXE".into();
        r.display_name = "Редактор | окно".into();
        r.publisher = "ООО \"Север\"".into();
        r.user = r"OPS\Ольга".into();
        r.path = Some(r"C:\Tools\render.exe".into());
        for q in [
            r#"title="редактор | окно" threads:4..8"#,
            r#"publisher="ооо ""север""""#,
            "exe^=ren exe$=.exe domain=ops account=ольга",
            r#"folder="c:\tools""#,
            "ram>=1GiB cpu<=0% missing:vram has:cpu",
            "threads!=2 pid:101 | pid:77",
            "pid:77 | ram:1024MiB..2GiB",
            "source=unavailable",
            "-has:vram",
        ] {
            let query = Query::new(q);
            assert_eq!(query.invalid_field(), None, "{q}");
            assert!(query.matches(&r), "{q}");
        }
        for q in [
            "ram>1GiB",
            "vram!=100",
            "exe=render",
            "missing:cpu",
            "pid:77 | threads>4",
            "| pid:101",
            "pid:101 |",
            "-threads:7..2",
            "cpu>2MiB",
            "has:not-a-field",
            r#"name:"broken"#,
        ] {
            assert!(!Query::new(q).matches(&r), "{q}");
        }
        r.memory = Some(u64::MAX);
        assert!(Query::new("ram=18446744073709551615B").matches(&r));
        assert!(!Query::new("ram=18446744073709551614B").matches(&r));
        for &m in Metric::ALL {
            let known = m.read(&r).is_some();
            assert_eq!(Query::new(&format!("has:{}", m.key())).matches(&r), known);
            assert_eq!(
                Query::new(&format!("missing:{}", m.key())).matches(&r),
                !known
            );
            assert_eq!(Query::new(&format!("{}>=0", m.key())).matches(&r), known);
        }
    }
}
