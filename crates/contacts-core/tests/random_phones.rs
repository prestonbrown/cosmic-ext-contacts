//! Randomized edits of phone numbers on both sides, checked against a plain record kept beside the cards: a merge is
//! right or clashes, a reopened draft merges like the live form, a save check never says "saved" for a lost edit and
//! never "lost" for a kept one, and undo right after a save gives back what the form showed.
//! `PHONE_SEEDS=from..to` widens the run; use `--release`.
mod common;
use common::cards::c3;
use contacts_core::raw::*;
use contacts_core::*;

// Every phone has an id; the truth is (digits, label, preferred) per id, kept beside the cards. `PHONE_SEEDS=from..to`.
struct R(u64);
impl R {
    fn new(s: u64) -> R {
        R(s.wrapping_mul(0xD1342543DE82EF95) | 1)
    }
    fn n(&mut self, k: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as usize) % k
    }
}
fn seeds() -> std::ops::Range<u64> {
    let s = std::env::var("PHONE_SEEDS").unwrap_or_else(|_| "500000..520000".into());
    let (a, b) = s.split_once("..").unwrap();
    a.parse().unwrap()..b.parse().unwrap()
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Ph {
    d: String,
    fmt: usize,
    l: usize,
    p: bool,
}
const L: [(&str, &str); 3] = [("home", "HOME"), ("work", "WORK"), ("mobile", "CELL")];
fn fm(p: &Ph) -> String {
    let d = &p.d;
    match p.fmt {
        0 => d.clone(),
        1 => format!("({}) {}-{}", &d[..3], &d[3..6], &d[6..]),
        2 => format!("{} {} {}", &d[..3], &d[3..6], &d[6..]),
        _ => format!("{}.{}", &d[..5], &d[5..]),
    }
}
fn pcard(r: &mut R, v: &[Option<Ph>], shuffle: bool) -> Card {
    let mut ls: Vec<String> = v
        .iter()
        .flatten()
        .map(|p| {
            format!(
                "TEL;TYPE={}{}:{}\r\n",
                L[p.l].1,
                if p.p { ",PREF" } else { "" },
                fm(p)
            )
        })
        .collect();
    if shuffle {
        for i in (1..ls.len()).rev() {
            let j = r.n(i + 1);
            ls.swap(i, j);
        }
    }
    c3(&ls.concat())
}
fn fresh(r: &mut R) -> String {
    (0..10).map(|_| char::from(b'0' + r.n(10) as u8)).collect()
}
fn ops(r: &mut R, v: &mut Vec<Option<Ph>>, n: usize) {
    for _ in 0..n {
        let i = r.n(v.len());
        match r.n(6) {
            0 => {
                let p = Ph {
                    d: fresh(r),
                    fmt: r.n(4),
                    l: r.n(3),
                    p: false,
                };
                v.push(Some(p));
            }
            1 => v[i] = None,
            k => {
                if let Some(p) = v[i].as_mut() {
                    match k {
                        2 => p.l = (p.l + 1) % 3,
                        3 => p.p = !p.p,
                        _ => {
                            p.d = fresh(r);
                            p.fmt = r.n(4);
                        }
                    }
                }
            }
        }
    }
}
fn form_of(o: &Card, base: &[Option<Ph>], mine: &[Option<Ph>]) -> Form {
    let mut f = Form::from_card(o);
    let old = std::mem::take(&mut f.phones);
    assert_eq!(old.len(), base.len());
    for (i, m) in mine.iter().enumerate() {
        if let Some(m) = m {
            let mut it = Item::new(fm(m), Label::known(L[m.l].0));
            it.preferred = m.p;
            if i < base.len() {
                it.origin = old[i].origin;
            }
            f.phones.push(it);
        }
    }
    f
}
fn got(c: &Card) -> Vec<(String, usize, bool)> {
    let mut v: Vec<_> = c
        .contact()
        .phones
        .iter()
        .map(|p| {
            (
                p.value
                    .chars()
                    .filter(char::is_ascii_digit)
                    .collect::<String>(),
                L.iter().position(|l| l.0 == p.label.name).unwrap(),
                p.preferred,
            )
        })
        .collect();
    v.sort();
    v
}
fn plain(v: &[Option<Ph>]) -> Vec<(String, usize, bool)> {
    let mut v: Vec<_> = v
        .iter()
        .flatten()
        .map(|p| (p.d.clone(), p.l, p.p))
        .collect();
    v.sort();
    v
}
/// What a merge must give, or None when the two sides changed one thing differently (a clash is the only right answer).
fn truth(b: &[Option<Ph>], m: &[Option<Ph>], t: &[Option<Ph>]) -> Option<Vec<Option<Ph>>> {
    let mut out = vec![];
    for i in 0..b.len() {
        let k = |p: &Option<Ph>| p.as_ref().map(|p| (p.d.clone(), p.l, p.p));
        let (kb, km, kt) = (k(&b[i]), k(&m[i]), k(&t[i]));
        if km == kb {
            out.push(t[i].clone());
            continue;
        }
        if kt == kb || km == kt {
            out.push(m[i].clone());
            continue;
        }
        let (Some(b), Some(m), Some(t)) = (&b[i], &m[i], &t[i]) else {
            return None;
        };
        fn pick<T: PartialEq + Clone>(b: &T, m: &T, t: &T) -> Option<T> {
            if m == b {
                Some(t.clone())
            } else if t == b || m == t {
                Some(m.clone())
            } else {
                None
            }
        }
        out.push(Some(Ph {
            d: pick(&b.d, &m.d, &t.d)?,
            fmt: 0,
            l: pick(&b.l, &m.l, &t.l)?,
            p: pick(&b.p, &m.p, &t.p)?,
        }));
    }
    out.extend(m[b.len()..].iter().cloned());
    out.extend(t[b.len()..].iter().cloned());
    Some(out)
}
/// The form of the live edit after a round trip through a stored draft.
fn reopened(c: &Case) -> Form {
    let mut e = Edit::begin(&c.o, &NoPhotos);
    e.form = c.f.clone();
    Edit::reopen(&e.draft("b", "u", DraftState::Editing)).form
}
struct Case {
    o: Card,
    th: Card,
    f: Form,
    e: Card,
    b: Vec<Option<Ph>>,
    m: Vec<Option<Ph>>,
    t: Vec<Option<Ph>>,
}
fn case(r: &mut R) -> Case {
    let b: Vec<Option<Ph>> = (0..1 + r.n(4))
        .map(|_| {
            Some(Ph {
                d: fresh(r),
                fmt: r.n(4),
                l: r.n(3),
                p: r.n(4) == 0,
            })
        })
        .collect();
    let (mut m, mut t) = (b.clone(), b.clone());
    let (a, c) = (1 + r.n(3), r.n(3));
    ops(r, &mut m, a);
    ops(r, &mut t, c);
    for p in t.iter_mut().flatten() {
        if r.n(2) == 0 {
            p.fmt = r.n(4)
        }
    }
    let o = pcard(r, &b, false);
    let th = pcard(r, &t, true);
    let f = form_of(&o, &b, &m);
    let e = apply(&o, &f);
    Case {
        o,
        th,
        f,
        e,
        b,
        m,
        t,
    }
}
fn merges(draft: bool) -> (u32, u32, Vec<String>) {
    let (mut clean, mut clash, mut bad) = (0, 0, vec![]);
    for s in seeds() {
        let mut r = R::new(s);
        let c = case(&mut r);
        let f = if draft { reopened(&c) } else { c.f.clone() };
        assert_eq!(got(&c.e), plain(&c.m), "seed {s}: apply");
        let m = merge(&c.o, &f, &c.th);
        if !m.is_clean() {
            clash += 1;
            continue;
        }
        clean += 1;
        let g = got(&m.apply(&c.th));
        let w = truth(&c.b, &c.m, &c.t).map(|w| plain(&w));
        // Both sides rewrote one entry so far that nobody can tell it is one (a deletion against a new number): keeping both is
        // right, so only a loss counts: a number someone made, or one nobody removed, that is not in the result.
        let nums = |v: &[Option<Ph>]| plain(v).into_iter().map(|x| x.0).collect::<Vec<_>>();
        let (nb, nm, nt) = (nums(&c.b), nums(&c.m), nums(&c.t));
        let lost = nm.iter().chain(&nt).any(|x| {
            (!nb.contains(x) || (nm.contains(x) && nt.contains(x))) && !g.iter().any(|y| y.0 == *x)
        });
        if w.is_some() && Some(&g) != w.as_ref() || lost {
            bad.push(format!(
                "seed {s}\n b {:?}\n m {:?}\n t {:?}\n got {g:?}",
                plain(&c.b),
                c.m,
                c.t
            ));
        }
    }
    (clean, clash, bad)
}
#[test]
fn random_live_merge_is_right_or_clashes() {
    let (a, b, bad) = merges(false);
    println!("live: clean {a}, clash {b}, wrong {}", bad.len());
    assert!(bad.is_empty(), "{}", bad[..bad.len().min(3)].join("\n"));
}
#[test]
fn random_draft_merge_is_right_or_clashes() {
    let (a, b, bad) = merges(true);
    println!("draft: clean {a}, clash {b}, wrong {}", bad.len());
    assert!(bad.is_empty(), "{}", bad[..bad.len().min(3)].join("\n"));
}
/// A reopened draft must merge like the live form: the same result, and a clash where the live form clashes.
#[test]
fn random_draft_like_live() {
    let (mut silent, mut differ, mut extra) = (vec![], vec![], 0);
    for s in seeds() {
        let mut r = R::new(s);
        let c = case(&mut r);
        let (a, b) = (merge(&c.o, &c.f, &c.th), merge(&c.o, &reopened(&c), &c.th));
        match (a.is_clean(), b.is_clean()) {
            (false, true) => silent.push(s),
            (true, false) => extra += 1,
            (true, true) if got(&a.apply(&c.th)) != got(&b.apply(&c.th)) => differ.push(s),
            _ => {}
        }
    }
    println!(
        "clash lost by the draft {} {:?}, other result {} {:?}, extra clashes {extra}",
        silent.len(),
        &silent[..silent.len().min(4)],
        differ.len(),
        &differ[..differ.len().min(4)]
    );
    assert!(silent.is_empty() && differ.is_empty());
}
/// A good save that the server reorders and reformats is present. A lost one (the server kept their card) is missing
/// whenever their card lacks something I changed.
#[test]
fn random_presence() {
    let (mut fs, mut fl, mut n) = (vec![], vec![], 0);
    for s in seeds() {
        let mut r = R::new(s);
        let c = case(&mut r);
        if got(&c.e) == got(&c.o) {
            continue;
        }
        n += 1;
        let mut sv = c.m.clone();
        for p in sv.iter_mut().flatten() {
            if r.n(2) == 0 {
                p.fmt = r.n(4)
            }
        }
        let back = pcard(&mut r, &sv, true);
        if !edit_present(&c.o, &c.e, &back) {
            fl.push(s)
        }
        let (tv, bv, mv) = (plain(&c.t), plain(&c.b), plain(&c.m));
        let nums = |v: &[(String, usize, bool)]| v.iter().map(|x| x.0.clone()).collect::<Vec<_>>();
        // Lost: something I added or changed is not there, or a number I took off is.
        let lost = mv.iter().any(|x| !bv.contains(x) && !tv.contains(x))
            || nums(&bv)
                .iter()
                .any(|x| !nums(&mv).contains(x) && nums(&tv).contains(x));
        if lost && edit_present(&c.o, &c.e, &c.th) {
            if fs.len() < 4 {
                println!("seed {s}\n b {bv:?}\n m {mv:?}\n t {tv:?}");
            }
            fs.push(s)
        }
    }
    println!(
        "{n} edits: false saved {} {:?}, false lost {} {:?}",
        fs.len(),
        &fs[..fs.len().min(5)],
        fl.len(),
        &fl[..fl.len().min(5)]
    );
    assert!(fs.is_empty() && fl.is_empty());
}
/// Undo right after a save gives back what the form showed; on a newer card it is right or it clashes.
#[test]
fn random_undo() {
    let mut bad = vec![];
    for s in seeds() {
        let mut r = R::new(s);
        let c = case(&mut r);
        let u = Undo::new(&c.o, &c.e);
        let m = u.against(&c.e, &NoPhotos);
        if !m.is_clean() || got(&m.apply(&c.e)) != got(&c.o) {
            bad.push(s)
        }
    }
    assert!(
        bad.is_empty(),
        "{} {:?}",
        bad.len(),
        &bad[..bad.len().min(5)]
    );
}
