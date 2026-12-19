//! The search index of one contact and the ranking of a query against it.
//!
//! Scores, highest first: a name or nickname that starts with the query (1000), a word of it (900), inside it
//! (800); then company, email, phone, address and notes in that order, each by start, word and inside; typos of a
//! name last (120). Accents and case never matter.

use crate::collate::fold;
use crate::model::Contact;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchField {
    Name,
    Nickname,
    Company,
    Email,
    Phone,
    Address,
    Notes,
}

#[derive(Clone, Copy)]
struct FieldSpan {
    kind: MatchField,
    start: u32,
    end: u32,
}

/// The folded searchable text of a contact in one buffer, with one range per field.
#[derive(Clone, Debug, Default)]
pub struct Index {
    text: Box<str>,
    fields: Box<[FieldSpan]>,
}

impl std::fmt::Debug for FieldSpan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}@{}..{}", self.kind, self.start, self.end)
    }
}

impl Default for FieldSpan {
    fn default() -> Self {
        FieldSpan {
            kind: MatchField::Name,
            start: 0,
            end: 0,
        }
    }
}

/// Notes longer than this are indexed up to here.
const NOTES_LIMIT: usize = 4000;
/// Fewest digits a phone search needs.
const MIN_PHONE_DIGITS: usize = 3;
const FUZZY_SCORE: u32 = 120;

fn digits_of(s: &str) -> String {
    s.chars().filter(char::is_ascii_digit).collect()
}

impl Index {
    pub fn build(c: &Contact) -> Index {
        let mut text = String::new();
        let mut fields = Vec::new();
        let mut add = |kind: MatchField, s: &str| {
            if s.trim().is_empty() {
                return;
            }
            let start = text.len();
            for ch in s.chars() {
                crate::collate::push_folded_char(ch, &mut text);
            }
            fields.push(FieldSpan {
                kind,
                start: start as u32,
                end: text.len() as u32,
            });
        };
        add(MatchField::Name, &c.display_name);
        let n = &c.name;
        let forms = [
            [&n.given, &n.additional, &n.family],
            [&n.family, &n.given, &n.additional],
        ];
        for f in forms {
            let s = f
                .iter()
                .filter(|p| !p.is_empty())
                .map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if !s.is_empty() && s != c.display_name {
                add(MatchField::Name, &s);
            }
        }
        for nick in &c.nicknames {
            add(MatchField::Nickname, nick);
        }
        add(MatchField::Company, &c.organization.name);
        for u in &c.organization.units {
            add(MatchField::Company, u);
        }
        add(MatchField::Company, &c.title);
        for e in &c.emails {
            add(MatchField::Email, &e.value);
        }
        for m in &c.members {
            add(MatchField::Email, &m.email);
        }
        for p in &c.phones {
            add(MatchField::Phone, &digits_of(&p.value));
        }
        for a in &c.addresses {
            add(MatchField::Address, &a.value.one_line());
        }
        let notes = &c.notes;
        let cut = (0..=NOTES_LIMIT.min(notes.len()))
            .rev()
            .find(|&i| notes.is_char_boundary(i))
            .unwrap_or(0);
        add(MatchField::Notes, &notes[..cut]);
        Index {
            text: text.into_boxed_str(),
            fields: fields.into_boxed_slice(),
        }
    }

    fn spans(&self) -> impl Iterator<Item = (MatchField, &str)> {
        self.fields
            .iter()
            .map(|f| (f.kind, &self.text[f.start as usize..f.end as usize]))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tier {
    Start,
    Word,
    Inside,
}

fn tier(field: &str, token: &str) -> Option<Tier> {
    let first = field.find(token)?;
    if first == 0 {
        return Some(Tier::Start);
    }
    for (i, _) in field.match_indices(token) {
        let before = field[..i].chars().next_back();
        if before.is_some_and(|b| !b.is_alphanumeric()) {
            return Some(Tier::Word);
        }
    }
    Some(Tier::Inside)
}

fn table(kind: MatchField, t: Tier) -> u32 {
    let (s, w, i) = match kind {
        MatchField::Name | MatchField::Nickname => (1000, 900, 800),
        MatchField::Company => (700, 650, 600),
        MatchField::Email => (600, 550, 500),
        MatchField::Phone => (480, 450, 450),
        MatchField::Address => (400, 350, 300),
        MatchField::Notes => (250, 200, 150),
    };
    match t {
        Tier::Start => s,
        Tier::Word => w,
        Tier::Inside => i,
    }
}

/// A query prepared once for many contacts.
pub struct Query {
    whole: String,
    tokens: Vec<String>,
    /// Digit strings a phone number may contain, longest first, when the query reads like a phone number.
    phone: Vec<String>,
}

impl Query {
    /// None when the query holds nothing to match.
    pub fn new(text: &str) -> Option<Query> {
        let folded = fold(text);
        let tokens: Vec<String> = folded.split_whitespace().map(str::to_string).collect();
        if tokens.is_empty() {
            return None;
        }
        let whole = tokens.join(" ");
        let phone_like = folded
            .chars()
            .all(|c| c.is_ascii_digit() || " +-().".contains(c));
        let d = digits_of(&folded);
        let mut phone = Vec::new();
        if phone_like && d.len() >= MIN_PHONE_DIGITS {
            phone.push(d.clone());
            // A national number written with its trunk 0 matches the same number stored with a country code.
            if let Some(rest) = d.strip_prefix('0')
                && !d.starts_with("00")
                && rest.len() >= 6
            {
                phone.push(rest.to_string());
            }
            let international = folded.trim_start().starts_with('+') || d.starts_with("00");
            if international {
                let d = d.strip_prefix("00").unwrap_or(&d);
                for cut in 1..=3 {
                    if let Some(rest) = d.get(cut..)
                        && rest.len() >= 5
                    {
                        phone.push(rest.to_string());
                    }
                }
            }
        }
        Some(Query {
            whole,
            tokens,
            phone,
        })
    }

    /// The best score and the field that gave it.
    pub fn score(&self, ix: &Index) -> Option<(u32, MatchField)> {
        let mut best: Option<(u32, MatchField)> = None;
        let mut consider = |s: u32, f: MatchField| {
            if best.is_none_or(|(b, _)| s > b) {
                best = Some((s, f));
            }
        };
        if self.tokens.len() > 1 {
            for (kind, text) in ix.spans() {
                if matches!(kind, MatchField::Name | MatchField::Nickname)
                    && text.starts_with(&self.whole)
                {
                    consider(table(kind, Tier::Start), kind);
                }
            }
        }
        // Every token must match somewhere; the weakest token sets the score.
        let mut weakest: Option<(u32, MatchField)> = None;
        let mut all = true;
        for tok in &self.tokens {
            let digit_token =
                tok.len() >= MIN_PHONE_DIGITS && tok.bytes().all(|b| b.is_ascii_digit());
            let mut hit: Option<(u32, MatchField)> = None;
            for (kind, text) in ix.spans() {
                if kind == MatchField::Phone && !digit_token {
                    continue;
                }
                if let Some(t) = tier(text, tok) {
                    let s = table(kind, t);
                    if hit.is_none_or(|(b, _)| s > b) {
                        hit = Some((s, kind));
                    }
                }
            }
            match hit {
                Some(h) => {
                    if weakest.is_none_or(|(w, _)| h.0 < w) {
                        weakest = Some(h);
                    }
                }
                None => {
                    all = false;
                    break;
                }
            }
        }
        if all && let Some((s, f)) = weakest {
            consider(s, f);
        }
        for cand in &self.phone {
            for (kind, text) in ix.spans() {
                if kind == MatchField::Phone && text.contains(cand.as_str()) {
                    let t = if text.starts_with(cand.as_str()) {
                        Tier::Start
                    } else {
                        Tier::Inside
                    };
                    consider(table(kind, t), kind);
                }
            }
        }
        if best.is_none() && self.fuzzy(ix) {
            return Some((FUZZY_SCORE, MatchField::Name));
        }
        best
    }

    /// Every token is a word of a name or company, or a typo of one.
    fn fuzzy(&self, ix: &Index) -> bool {
        self.tokens.iter().all(|tok| {
            ix.spans()
                .filter(|(k, _)| {
                    matches!(
                        k,
                        MatchField::Name | MatchField::Nickname | MatchField::Company
                    )
                })
                .any(|(_, text)| {
                    text.split(|c: char| !c.is_alphanumeric())
                        .filter(|w| !w.is_empty())
                        .any(|w| near(tok, w))
                })
        })
    }
}

/// A token is near a word when it is within a typo or two of the word or of the word's start.
fn near(token: &str, word: &str) -> bool {
    let t: Vec<char> = token.chars().take(24).collect();
    if t.len() < 3 {
        return false;
    }
    let w: Vec<char> = word.chars().take(24).collect();
    let (Some(&t0), Some(&w0)) = (t.first(), w.first()) else {
        return false;
    };
    // A typo in the first letter is not forgiven, except a swap of the first two.
    if t0 != w0 && !(t.len() > 1 && w.len() > 1 && t[1] == w0 && t[0] == w[1]) {
        return false;
    }
    let allowed = if t.len() >= 7 { 2 } else { 1 };
    let prefix = &w[..w.len().min(t.len())];
    osa(&t, prefix) <= allowed || osa(&t, &w) <= allowed
}

/// Edit distance with insert, delete, replace and swap of neighbors each counting one.
fn osa(a: &[char], b: &[char]) -> usize {
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > 2 {
        return 3;
    }
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[n][m]
}
