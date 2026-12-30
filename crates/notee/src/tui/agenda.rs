use notee_core::vault::NoteRecord;
use std::path::PathBuf;

pub(super) struct Agenda {
    pub all: bool,
    pub today: String,
    pub return_to: Option<PathBuf>,
}

pub(super) fn today() -> String {
    let t = notee_core::local_time((notee_core::schedule::now_ms() / 1000) as i64);
    format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)
}

// Only validated, zero-padded dates can be compared lexicographically.
#[derive(PartialOrd, Ord, PartialEq, Eq, Debug)]
enum Due<'a> {
    Date(&'a str),
    Invalid,
    Missing,
}

fn due(value: Option<&String>) -> Due<'_> {
    let Some(s) = value else { return Due::Missing };
    if s.len() != 10
        || !s.is_ascii()
        || &s[4..5] != "-"
        || &s[7..8] != "-"
        || !s
            .bytes()
            .enumerate()
            .all(|(i, b)| matches!(i, 4 | 7) || b.is_ascii_digit())
    {
        return Due::Invalid;
    }
    let y = s[..4].parse::<u32>().unwrap();
    let days = match &s[5..7] {
        "02" if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        "02" => 28,
        "04" | "06" | "09" | "11" => 30,
        "01" | "03" | "05" | "07" | "08" | "10" | "12" => 31,
        _ => return Due::Invalid,
    };
    if y > 0 && (1..=days).contains(&s[8..].parse::<u32>().unwrap()) {
        Due::Date(s)
    } else {
        Due::Invalid
    }
}

impl Agenda {
    pub fn indices(&self, notes: &[NoteRecord]) -> Vec<usize> {
        let mut tasks = Vec::new();
        for (index, note) in notes.iter().enumerate() {
            if !matches!(
                note.properties.get("status").map(String::as_str),
                Some("todo" | "doing")
            ) {
                continue;
            }
            let date = due(note.properties.get("due"));
            if self.all || matches!(date, Due::Date(d) if d <= self.today.as_str()) {
                tasks.push((date, &note.rel_path, index));
            }
        }
        tasks.sort_unstable();
        tasks.into_iter().map(|(_, _, i)| i).collect()
    }

    pub fn meta(&self, note: &NoteRecord) -> String {
        let label = match due(note.properties.get("due")) {
            Due::Date(d) if d < self.today.as_str() => format!("逾期 {d}"),
            Due::Date(d) if d == self.today => "今天到期".into(),
            Due::Date(d) => d.to_owned(),
            Due::Invalid => "日期无效".into(),
            Due::Missing => "无日期".into(),
        };
        let status = if note.properties["status"] == "doing" {
            "进行中"
        } else {
            "待办"
        };
        format!("{label} · {status} · {}", note.rel_path.display())
    }
}
