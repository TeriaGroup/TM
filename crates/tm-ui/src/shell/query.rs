//! Process search. Parse once per new listing; quoted phrases and negation compose with fields.
use tm_windows::details::{Group, Record};

#[derive(Default)]
pub(super) struct Query(Vec<(bool, Term)>);
enum Term {
    Text(String),
    TextField(String, String),
    Number(String, Option<u32>),
    Threshold(String, Option<f64>, bool),
}
impl Query {
    pub fn new(q: &str) -> Self {
        let mut words = Vec::new();
        let mut word = String::new();
        let mut quote = false;
        for c in q.trim().chars() {
            if c == '"' {
                quote = !quote
            } else if c.is_whitespace() && !quote {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            } else {
                word.push(c);
            }
        }
        if !word.is_empty() {
            words.push(word)
        }
        Self(
            words
                .into_iter()
                .map(|word| {
                    let lower = word.to_lowercase();
                    let negative = lower.starts_with('-') && lower.len() > 1;
                    let value = if negative { &lower[1..] } else { &lower };
                    let term = if let Some((field, data)) = value.split_once(':')
                        && [
                            "pid",
                            "parent",
                            "session",
                            "user",
                            "path",
                            "name",
                            "publisher",
                            "type",
                            "state",
                            "engine",
                        ]
                        .contains(&field)
                    {
                        if matches!(field, "pid" | "parent" | "session") {
                            Term::Number(field.into(), data.parse().ok())
                        } else {
                            Term::TextField(field.into(), data.into())
                        }
                    } else if let Some(at) = value.find(['>', '<'])
                        && ["cpu", "gpu", "ram", "disk", "net"].contains(&&value[..at])
                    {
                        let n = value[at + 1..]
                            .replace(',', ".")
                            .parse::<f64>()
                            .ok()
                            .filter(|n| n.is_finite() && *n >= 0.);
                        Term::Threshold(value[..at].into(), n, value.as_bytes()[at] == b'>')
                    } else {
                        Term::Text(value.into())
                    };
                    (negative, term)
                })
                .collect(),
        )
    }
    pub fn matches(&self, r: &Record) -> bool {
        self.0.iter().all(|(negative, term)| {
            let contains = |s: &str, v: &str| !v.is_empty() && s.to_lowercase().contains(v);
            let hit = match term {
                Term::Text(q) => {
                    r.key.pid.to_string().contains(q)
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
                        .any(|s| contains(s, q))
                }
                Term::Number(_, None) | Term::Threshold(_, None, _) => return false,
                Term::Number(k, n) => n.is_some_and(|v| {
                    v == match k.as_str() {
                        "pid" => r.key.pid,
                        "parent" => r.parent,
                        _ => r.session,
                    }
                }),
                Term::TextField(k, v) => match k.as_str() {
                    "type" => matches!(
                        (r.group, v.as_str()),
                        (Group::App, "app" | "приложение")
                            | (Group::Background, "background" | "фон")
                            | (Group::Windows, "windows" | "система")
                    ),
                    "state" => match v.as_str() {
                        "eco" => r.efficiency == Some(true),
                        "readonly" => r.observed_only,
                        _ => false,
                    },
                    "user" => contains(&r.user, v),
                    "name" => contains(&r.name, v) || contains(&r.display_name, v),
                    "path" => contains(r.path.as_deref().unwrap_or(""), v),
                    "publisher" => contains(&r.publisher, v),
                    _ => contains(r.graphics.gpu.engine.as_deref().unwrap_or(""), v),
                },
                Term::Threshold(k, n, gt) => {
                    let x = match k.as_str() {
                        "cpu" => r.cpu,
                        "gpu" => r.graphics.gpu.percent.map(f64::from),
                        "ram" => r.memory.map(|x| x as f64 / 1_048_576.),
                        "disk" => r.disk_bps.map(|v| v / 1_048_576.),
                        _ => r.network_bps.map(|v| v / 1_048_576.),
                    };
                    x.zip(*n)
                        .is_some_and(|(x, n)| if *gt { x > n } else { x < n })
                }
            };
            hit != *negative
        })
    }
    pub fn invalid_field(&self) -> Option<&str> {
        self.0.iter().find_map(|(_, t)| match t {
            Term::Number(k, None) | Term::Threshold(k, None, _) => Some(k.as_str()),
            _ => None,
        })
    }
}
