//! Damaged copies of every sample file, fed to the readers: whatever is
//! wrong with a file, loading it must end in a board or an error, never in
//! a panic, and soon.
//!
//! The damage is random but repeatable. A normal test run does a few
//! rounds per sample; for a long run:
//!
//! ```sh
//! FREEBV_MUTATION_ROUNDS=5000 cargo test -p freebv-formats --release mutations -- --nocapture
//! ```
//!
//! `FREEBV_MUTATION_ONLY` limits it to samples whose name contains the
//! given text, and `FREEBV_MUTATION_SEED` starts it elsewhere. A file that
//! breaks a reader is written to the temp folder.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::{load_with, xzz, LoadOptions};

/// Loading one damaged sample may take this long (debug builds on a busy
/// machine included).
const TOO_SLOW: Duration = Duration::from_secs(20);

/// xorshift64*: small, fast and the same everywhere.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Numbers that tend to break readers: extremes, and ones a file has no
/// reason to hold.
const NUMBERS: [&str; 16] = [
    "0",
    "-1",
    "1",
    "65535",
    "2147483647",
    "-2147483648",
    "4294967295",
    "4294967296",
    "9223372036854775807",
    "18446744073709551615",
    "1e308",
    "-1e308",
    "1e-320",
    "nan",
    "inf",
    "99999999999999999999999999",
];

const WORDS: [u32; 10] = [
    0,
    1,
    0xff,
    0xffff,
    0x7fff_ffff,
    0x8000_0000,
    0xffff_ffff,
    0xffff_fff0,
    0x7ff0_0000,
    0x7ff8_0000,
];

/// Where the run of digits around `at` starts and ends.
fn number_at(b: &[u8], at: usize) -> Option<(usize, usize)> {
    let part = |c: u8| c.is_ascii_digit() || matches!(c, b'.' | b'-' | b'+');
    let from = (at..b.len().min(at + 200)).find(|&i| b[i].is_ascii_digit())?;
    let start = (0..from).rev().take_while(|&i| part(b[i])).last();
    let end = (from..b.len()).find(|&i| !part(b[i])).unwrap_or(b.len());
    Some((start.unwrap_or(from), end))
}

/// One to eight pieces of damage.
fn damage(sample: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut b = sample.to_vec();
    for _ in 0..=rng.below(8) {
        if b.is_empty() {
            break;
        }
        // Headers hold the counts and offsets: hit them more often.
        let at = match rng.below(4) {
            0 => rng.below(b.len().min(512)),
            _ => rng.below(b.len()),
        };
        match rng.below(9) {
            0 => b[at] ^= 1 << rng.below(8),
            1 => b[at] = rng.next() as u8,
            2 | 3 => {
                let w = WORDS[rng.below(WORDS.len())].to_le_bytes();
                for (i, v) in w.into_iter().enumerate() {
                    if let Some(x) = b.get_mut(at + i) {
                        *x = v;
                    }
                }
            }
            4 | 5 => {
                if let Some((s, e)) = number_at(&b, at) {
                    let n = NUMBERS[rng.below(NUMBERS.len())];
                    b.splice(s..e, n.bytes());
                }
            }
            6 => b.truncate(at),
            7 => {
                let end = (at + 1 + rng.below(64)).min(b.len());
                b.drain(at..end);
            }
            _ => {
                let end = (at + 1 + rng.below(200)).min(b.len());
                let piece = b[at..end].to_vec();
                b.splice(at..at, piece);
            }
        }
    }
    b
}

/// A file to damage. `wrap` packs the damaged bytes into the container the
/// format uses; damaged from outside, most of those only fail to unpack.
struct Sample {
    name: String,
    bytes: Vec<u8>,
    wrap: fn(Vec<u8>) -> Vec<u8>,
}

/// A made-up EasyEDA project as one text, its files set apart by a line.
const NEXT_FILE: &str = "\n<<next file>>\n";

fn wrap_easyeda(text: Vec<u8>) -> Vec<u8> {
    let text = String::from_utf8_lossy(&text);
    let names = crate::easyeda::tests::FILES.map(|(name, _)| name);
    let files: Vec<(&str, &[u8])> = (names.into_iter())
        .zip(text.split(NEXT_FILE).map(str::as_bytes))
        .collect();
    crate::zip::tests::make_many(&files)
}

fn samples() -> Vec<Sample> {
    let new = |(name, bytes): (String, Vec<u8>)| Sample {
        name,
        bytes,
        wrap: |b| b,
    };
    let text = |name: &str, s: &str| (name.to_string(), s.as_bytes().to_vec());
    let inside = [
        Sample {
            name: "made-up inside of fz".into(),
            bytes: crate::fz::tests::CONTENT.into(),
            wrap: |b| crate::fz::testutil::container(&String::from_utf8_lossy(&b), "a\tb\n"),
        },
        Sample {
            name: "made-up inside of easyeda".into(),
            bytes: (crate::easyeda::tests::FILES.map(|(_, text)| text))
                .join(NEXT_FILE)
                .into(),
            wrap: wrap_easyeda,
        },
        Sample {
            name: "made-up xzz part".into(),
            bytes: xzz::synth::sample_part(),
            wrap: |b| xzz::synth::with_part(b, &xzz::synth::dummy_key()),
        },
    ];
    let mut out = vec![
        text("made-up brd", crate::brd::tests::SAMPLE),
        text("made-up brd2", crate::brd2::tests::SAMPLE),
        text("made-up bdv", crate::bdv::tests::SAMPLE),
        text("made-up bvr1", crate::bvr::tests::V1),
        text("made-up bvr3", crate::bvr::tests::V3),
        text("made-up gencad", crate::gencad::tests::SAMPLE),
        text("made-up kicad", crate::kicad::tests::SAMPLE),
        text("made-up eagle", crate::eagle::tests::SAMPLE),
        text("made-up pads", crate::pads::tests::SAMPLE),
        text("made-up hyperlynx", crate::hyperlynx::tests::SAMPLE),
        text("made-up ipc2581", crate::ipc2581::tests::SAMPLE),
        text("made-up allegro", crate::allegro::tests::SAMPLE),
        ("made-up tvw".into(), crate::tvw::synth::sample()),
        ("made-up cst".into(), crate::cst::tests::sample()),
        ("made-up altium".into(), crate::altium::tests::sample()),
        ("made-up easyeda".into(), crate::easyeda::tests::sample()),
        (
            "made-up fz".into(),
            crate::fz::testutil::container(crate::fz::tests::CONTENT, "a\tb\n"),
        ),
        (
            "made-up xzz".into(),
            xzz::synth::sample(&xzz::synth::dummy_key(), 0),
        ),
        (
            "made-up two-sided xzz".into(),
            xzz::synth::two_sided(&xzz::synth::dummy_key()),
        ),
    ];
    let root = std::env::var_os("FREEBV_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|d| d.file_name() != "external")
        .filter_map(|d| std::fs::read_dir(d.path()).ok())
        .flatten()
        .flatten()
        .map(|f| f.path())
        .collect();
    files.sort();
    for f in files {
        let name = f.file_name().unwrap_or_default().to_string_lossy();
        if name.ends_with(".pdf") || name.ends_with("LICENSE.txt") {
            continue;
        }
        if let Ok(b) = std::fs::read(&f) {
            out.push((name.into_owned(), b));
        }
    }
    out.into_iter().map(new).chain(inside).collect()
}

#[test]
fn damaged_files_never_break_a_reader() {
    let var = |k: &str| std::env::var(k).ok();
    let number = |k: &str| var(k).and_then(|v| v.parse::<u64>().ok());
    let asked = number("FREEBV_MUTATION_ROUNDS");
    let only = var("FREEBV_MUTATION_ONLY").unwrap_or_default();
    let options = LoadOptions {
        xzz_key: Some(xzz::synth::dummy_key()),
        ..LoadOptions::default()
    };
    let mut failed = Vec::new();
    for (n, s) in samples().into_iter().enumerate() {
        let (name, sample) = (s.name, s.bytes);
        if !name.contains(&only) {
            continue;
        }
        // Big files are slow to read: fewer rounds in a normal run.
        let rounds = asked.unwrap_or(match sample.len() {
            0..=20_000 => 60,
            20_001..=300_000 => 4,
            _ => 1,
        });
        let first = number("FREEBV_MUTATION_SEED").unwrap_or(1);
        let mut slowest = Duration::ZERO;
        let mut loaded = 0;
        for round in first..first + rounds {
            let mut rng = Rng((round << 8 | n as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let file = (s.wrap)(damage(&sample, &mut rng));
            let t = Instant::now();
            let r = catch_unwind(AssertUnwindSafe(|| {
                load_with(&file, None, &options).map(|l| l.board.validate())
            }));
            let took = t.elapsed();
            slowest = slowest.max(took);
            let problem = match r {
                Err(_) => "panicked".to_string(),
                Ok(Ok(Err(e))) => format!("gave a broken board: {e}"),
                Ok(_) if took > TOO_SLOW => format!("took {took:?}"),
                Ok(r) => {
                    loaded += usize::from(r.is_ok());
                    continue;
                }
            };
            let keep = std::env::temp_dir().join(format!("freebv-mutation-{n}-{round}"));
            let _ = std::fs::write(&keep, &file);
            failed.push(format!(
                "{name}, round {round}: {problem} ({})",
                keep.display()
            ));
        }
        if asked.is_some() {
            println!("{name}: {rounds} rounds, {loaded} still loaded, slowest {slowest:?}");
        }
    }
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}
