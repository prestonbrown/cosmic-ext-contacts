//! Load and search timings over made-up contacts. Run: cargo run --release -p contacts-core --example bench [count] [inline]
//! `inline` puts a 24 KB embedded photo on every fifth card instead of a file location.

use std::time::Instant;

use contacts_core::{Batch, ContactId, Directory, Scope, SortOrder};

const GIVEN: [&str; 40] = [
    "Ann",
    "Bob",
    "Cy",
    "Dana",
    "Eve",
    "Finn",
    "Gia",
    "Hal",
    "Ida",
    "Jon",
    "Kay",
    "Lou",
    "Mia",
    "Ned",
    "Ola",
    "Pat",
    "Quin",
    "Rae",
    "Sam",
    "Tia",
    "Uma",
    "Vic",
    "Wes",
    "Xia",
    "Yan",
    "Zed",
    "Jos\u{e9}",
    "\u{c9}lodie",
    "Zo\u{eb}",
    "Bj\u{f6}rn",
    "Ren\u{e9}e",
    "\u{d8}ystein",
    "Anna",
    "Marie",
    "Tom",
    "Lena",
    "Omar",
    "Priya",
    "Sven",
    "Yuki",
];
const FAMILY: [&str; 40] = [
    "Adams",
    "Baker",
    "Chen",
    "Diaz",
    "Evans",
    "Fox",
    "Gray",
    "Hill",
    "Ito",
    "Jones",
    "Kim",
    "Lee",
    "Marsh",
    "Nash",
    "Ode",
    "Pine",
    "Quinn",
    "Roe",
    "Sample",
    "Tyler",
    "Upton",
    "Vega",
    "West",
    "Xu",
    "Young",
    "Zhou",
    "M\u{fc}ller",
    "Garc\u{ed}a",
    "Sm\u{f8}rrebr\u{f8}d",
    "O'Neil",
    "van der Berg",
    "de la Cruz",
    "Nowak",
    "Silva",
    "Kovacs",
    "Haddad",
    "Singh",
    "Larsen",
    "Moreau",
    "Rossi",
];

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn card(i: usize, rng: &mut Rng, inline: bool) -> String {
    let (g, f) = (GIVEN[rng.below(40)], FAMILY[rng.below(40)]);
    let mut s = format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:bench-{i}\r\nN:{f};{g};;;\r\nFN:{g} {f}\r\nEMAIL;TYPE=HOME:{}.{}{i}@example.com\r\nTEL;TYPE=CELL:+1 555 {:03} {:04}\r\n",
        g.to_lowercase(),
        f.to_lowercase().replace(' ', ""),
        rng.below(1000),
        rng.below(10000)
    );
    if i.is_multiple_of(2) {
        s += &format!(
            "ORG:Example {} Co\r\nTITLE:Engineer\r\n",
            FAMILY[rng.below(40)]
        );
    }
    if i.is_multiple_of(3) {
        s += &format!(
            "ADR;TYPE=HOME:;;{} Main St;Sampleton;ST;00000;USA\r\n",
            i % 900
        );
    }
    if i.is_multiple_of(4) {
        s += "BDAY:1980-04-02\r\nCATEGORIES:Family,Work\r\n";
    }
    if i.is_multiple_of(5) {
        s += "NOTE:Met at the fair in 2019\\nLikes tea\r\n";
        if inline {
            let b64 = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=".repeat(900);
            s += "PHOTO;ENCODING=b;TYPE=JPEG:";
            for chunk in b64.as_bytes().chunks(74) {
                s += std::str::from_utf8(chunk).unwrap();
                s += "\r\n ";
            }
            s += "\r\n";
        } else {
            s += &format!("PHOTO;VALUE=uri:file:///scratch/photos/{i}.jpg\r\n");
        }
    }
    s += "END:VCARD\r\n";
    s
}

fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find(|l| l.starts_with("VmRSS")).map(|l| {
                l.split_whitespace()
                    .nth(1)
                    .unwrap_or("0")
                    .parse()
                    .unwrap_or(0)
            })
        })
        .unwrap_or(0)
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() as f64 * p) as usize).min(v.len() - 1)]
}

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(5000);
    let inline = std::env::args().nth(2).as_deref() == Some("inline");
    let mut rng = Rng(42);
    let texts: Vec<(ContactId, String)> = (0..n)
        .map(|i| {
            (
                ContactId::new("book", &format!("bench-{i}")),
                card(i, &mut rng, inline),
            )
        })
        .collect();
    let bytes: usize = texts.iter().map(|t| t.1.len()).sum();
    println!(
        "cards {n}, vCard text {:.1} MB, photos {}, load average {}",
        bytes as f64 / 1e6,
        if inline { "inline" } else { "locations" },
        std::fs::read_to_string("/proc/loadavg")
            .unwrap_or_default()
            .trim()
    );

    let rss0 = rss_kb();
    let mut loads = Vec::new();
    let mut keep = None;
    let mut first_rss = 0;
    for run in 0..10 {
        let batch = Batch {
            put: texts.clone(),
            remove: vec![],
        };
        let t = Instant::now();
        let mut d = Directory::new();
        d.apply(batch);
        loads.push(t.elapsed().as_secs_f64() * 1000.0);
        if run == 0 {
            first_rss = rss_kb();
        }
        keep = Some(d);
    }
    let d = keep.unwrap();
    println!(
        "full load: median {:.1} ms, p95 {:.1} ms, max {:.1} ms",
        pct(&mut loads.clone(), 0.5),
        pct(&mut loads.clone(), 0.95),
        loads.iter().cloned().fold(0.0, f64::max)
    );
    println!(
        "memory after the first load: {:.1} MB resident over the start, for {n} cards",
        first_rss.saturating_sub(rss0) as f64 / 1024.0
    );

    let t = Instant::now();
    let rows = d.rows(Scope::All);
    println!(
        "rows(all): {} rows in {:.2} ms",
        rows.len(),
        t.elapsed().as_secs_f64() * 1000.0
    );

    let queries = [
        "a",
        "an",
        "ann",
        "mar",
        "marsh",
        "mara m",
        "jos",
        "jose",
        "m\u{fc}ller",
        "muller",
        "example",
        "555",
        "555 123",
        "+1 555 12",
        "5551234567",
        "main st",
        "fair",
        "tea",
        "xyzzy",
        "marsch",
        "smmers",
        "zzzz",
        "ann lee",
        "j",
    ];
    let mut all = Vec::new();
    for q in queries {
        let mut times = Vec::new();
        let mut hits = 0;
        for _ in 0..40 {
            let t = Instant::now();
            hits = d.search(q, Scope::All).len();
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        all.extend(times.iter().cloned());
        println!(
            "search {q:>12?}: {hits:>5} hits, median {:.2} ms, max {:.2} ms",
            pct(&mut times.clone(), 0.5),
            times.iter().cloned().fold(0.0, f64::max)
        );
    }
    println!(
        "search overall: p50 {:.2} ms, p95 {:.2} ms, p99 {:.2} ms, max {:.2} ms",
        pct(&mut all.clone(), 0.5),
        pct(&mut all.clone(), 0.95),
        pct(&mut all.clone(), 0.99),
        all.iter().cloned().fold(0.0, f64::max)
    );

    let mut d = d;
    let extra: Vec<(ContactId, String)> = (0..200)
        .map(|i| {
            (
                ContactId::new("book", &format!("extra-{i}")),
                card(n + i, &mut rng, false),
            )
        })
        .collect();
    let mut puts = Vec::new();
    for (id, text) in extra {
        let t = Instant::now();
        d.apply(Batch {
            put: vec![(id, text)],
            remove: vec![],
        });
        puts.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    println!(
        "adding one card to {n}: median {:.3} ms, max {:.3} ms",
        pct(&mut puts.clone(), 0.5),
        puts.iter().cloned().fold(0.0, f64::max)
    );
    d.set_sort_order(SortOrder::Last);
    let t = Instant::now();
    let rows = d.rows(Scope::All);
    println!(
        "rows(all) by last name: {} rows in {:.2} ms",
        rows.len(),
        t.elapsed().as_secs_f64() * 1000.0
    );
}
