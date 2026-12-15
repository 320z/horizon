//! Deterministic bench for saving a section: `PalettedContainer::pack_nbt`
//! with no palette budget (the from-scratch pack path) over synthetic block
//! (4096-cell) and biome (64-cell) containers, uniform and non-uniform,
//! palette sizes 1..300+, resident saved-form and stale (unused/reordered).
//!
//!     cargo run --profile fast -p horizon-client-lib --example section_pack_bench -- --json [--small]
//!
//! Every container is checked against an independent canonical form built
//! here (first-occurrence palette, vanilla saved bit widths, zero padding),
//! reloaded through `from_packed`, and folded into `output_hash`. Any
//! mismatch exits 3. `--small` shrinks the workload for callgrind.
use horizon_core::{
    nbt::Tag,
    paletted::{PalettedContainer, SavedPaletteBudget, Strategy},
};
use std::{hint::black_box, process::ExitCode, sync::Arc, time::Instant};

const BLOCKS: Strategy = Strategy::blocks(16);
const BIOMES: Strategy = Strategy::biomes(16);

fn hash_int(x: u32, y: u32, salt: u32) -> u32 {
    let mut h =
        x.wrapping_mul(0x27D4_EB2D) ^ y.wrapping_mul(0x1656_67B1) ^ salt.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h
}

fn values(pattern: usize, entries: usize, seed: u32) -> Vec<u32> {
    let mut v: Vec<u32> = match pattern % 14 {
        0 => vec![42; entries],
        1 => (0..entries)
            .map(|i| if i & 1 == 0 { 10 } else { 20 })
            .collect(),
        2 => (0..entries)
            .map(|i| {
                let layer = [3, 3, 1, 1, 2, 4, 5, 6][(i >> 8) % 8];
                let ore = hash_int(i as u32, (i >> 8) as u32, seed) % 97;
                if ore == 0 { 77 } else { layer }
            })
            .collect(),
        3 => (0..entries).map(|i| ((i / 16) % 5) as u32 + 200).collect(),
        4 => (0..entries)
            .map(|i| (hash_int(i as u32, seed, 4) % 16) * 3 + 5)
            .collect(),
        5 => {
            let mut v: Vec<u32> = (0..entries)
                .map(|i| (hash_int(i as u32, seed, 5) % 17) + 1000)
                .collect();
            for k in 0..17.min(entries) {
                v[k] = 1000 + k as u32;
            }
            v
        }
        6 => (0..entries)
            .map(|i| hash_int(i as u32, seed, 6) % 64 + 300)
            .collect(),
        7 => (0..entries).map(|i| ((i / 512) % 3) as u32 + 50).collect(),
        8 => (0..entries)
            .map(|i| {
                if i % 997 == 0 {
                    900 + (i % 3) as u32
                } else {
                    9
                }
            })
            .collect(),
        9 => (0..entries)
            .map(|i| 70_000 + (hash_int(i as u32, seed, 9) % 40) * 131)
            .collect(),
        10 => (0..entries)
            .map(|i| hash_int(i as u32, seed, 10) % 129 + 11)
            .collect(),
        11 => (0..entries)
            .map(|i| hash_int(i as u32, seed, 11) % 300 + 7)
            .collect(),
        12 => {
            // First occurrences run descending, then a two-value filler.
            let mut v = vec![8u32; entries];
            for (k, cell) in v.iter_mut().take(12).enumerate() {
                *cell = 90u32.wrapping_sub(10 * k as u32);
            }
            v
        }
        _ => (0..entries)
            .map(|i| (hash_int(i as u32, seed, 13) % 32) + 500)
            .collect(),
    };
    if entries == 64 {
        match pattern % 5 {
            0 => v = vec![3; entries],
            1 => v = (0..entries).map(|i| (i % 2) as u32 + 2).collect(),
            2 => {
                v = (0..entries)
                    .map(|i| (hash_int(i as u32, seed, 21) % 4) + 1)
                    .collect()
            }
            3 => v = (0..entries).map(|i| (i % 8) as u32).collect(),
            _ => {
                v = (0..entries)
                    .map(|i| (hash_int(i as u32, seed, 24) % 9) + 1)
                    .collect()
            }
        }
    }
    v
}

fn make_blocks(pattern: usize, seed: u32) -> PalettedContainer {
    let vals = values(pattern, 4096, seed);
    let mut c = PalettedContainer::from_values(BLOCKS, &vals);
    if pattern % 14 == 3 {
        // Stale palette: an unused entry left behind by an edit round-trip.
        let old = c.set(0, 9999);
        c.set(0, old);
    }
    c
}

fn name(id: u32) -> Tag {
    Tag::String(format!("minecraft:bench_{id}").as_str().into())
}

/// Vanilla saved bit width, derived here from the palette length alone for
/// the oracle (independent of the code under test): blocks list widths are
/// 4..=8, biomes 1..=3, beyond that the declared width is `ceil_log2(len)`.
fn expected_bits(entries: usize, len: usize) -> u8 {
    if len <= 1 {
        return 0;
    }
    let ceil = (usize::BITS - (len - 1).leading_zeros()) as u8;
    if entries == 4096 { ceil.max(4) } else { ceil }
}

fn expected(strategy_entries: usize, vals: &[u32]) -> (Vec<u32>, u8, Option<Vec<u64>>) {
    let mut palette: Vec<u32> = Vec::new();
    let mut ids: Vec<u32> = Vec::with_capacity(vals.len());
    for &val in vals {
        let id = match palette.iter().position(|&v| v == val) {
            Some(id) => id as u32,
            None => {
                palette.push(val);
                palette.len() as u32 - 1
            }
        };
        ids.push(id);
    }
    let bits = expected_bits(strategy_entries, palette.len());
    if bits == 0 {
        return (palette, 0, None);
    }
    let per = 64 / bits as usize;
    let data = ids
        .chunks(per)
        .map(|chunk| {
            chunk
                .iter()
                .enumerate()
                .fold(0u64, |w, (i, &id)| w | u64::from(id) << (i * bits as usize))
        })
        .collect();
    (palette, bits, Some(data))
}

fn expected_tag(palette: &[u32], data: &Option<Vec<i64>>) -> Tag {
    let mut fields = vec![(
        "palette",
        Tag::List(palette.iter().copied().map(name).collect::<Vec<_>>()),
    )];
    if let Some(words) = data {
        fields.push(("data", Tag::LongArray(words.clone())));
    }
    Tag::compound(fields)
}

struct Hasher(u64, u64);
impl Hasher {
    fn mix(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3);
            self.1 = (self.1.wrapping_add(u64::from(b))).wrapping_mul(0x9E37_79B97F4A7C15);
            self.1 ^= self.1 >> 29;
        }
    }
    fn u32s(&mut self, vals: &[u32]) {
        for v in vals {
            self.mix(&v.to_le_bytes());
        }
    }
    fn u64s(&mut self, vals: &[u64]) {
        for v in vals {
            self.mix(&v.to_le_bytes());
        }
    }
    fn tag(&mut self, tag: &Tag) {
        match tag {
            Tag::String(s) => {
                self.mix(b"S");
                for unit in &s.0 {
                    self.mix(&unit.to_le_bytes());
                }
            }
            Tag::LongArray(words) => {
                self.mix(b"L");
                for w in words {
                    self.mix(&w.to_le_bytes());
                }
            }
            Tag::List(items) => {
                self.mix(b"[");
                for item in items {
                    self.tag(item);
                }
                self.mix(b"]");
            }
            Tag::Compound(fields) => {
                self.mix(b"{");
                for (k, v) in fields {
                    for unit in &k.0 {
                        self.mix(&unit.to_le_bytes());
                    }
                    self.tag(v);
                }
                self.mix(b"}");
            }
            other => {
                self.mix(format!("{other:?}").as_bytes());
            }
        }
    }
    fn hex(&self) -> String {
        format!("{:016x}{:016x}", self.0, self.1)
    }
}

fn fail(msg: String) -> ! {
    eprintln!("section_pack_bench: oracle mismatch: {msg}");
    std::process::exit(3);
}

fn check(container: &PalettedContainer, strategy: Strategy, label: &str, hasher: &mut Hasher) {
    let entries = strategy.entries();
    let mut vals = vec![0u32; entries];
    container.unpack(&mut vals);
    let (palette, bits, data) = expected(entries, &vals);
    let packed = container.pack();
    if packed.palette != palette || packed.bits != bits || packed.data != data {
        fail(format!(
            "{label}: pack mismatch bits {} vs {bits}, palette {:?} vs {:?}",
            packed.bits,
            &packed.palette[..packed.palette.len().min(8)],
            &palette[..palette.len().min(8)]
        ));
    }
    let data_i64: Option<Vec<i64>> = data.as_ref().map(|w| w.iter().map(|&x| x as i64).collect());
    let want_tag = expected_tag(&palette, &data_i64);
    let got_tag = container.pack_nbt(None, name);
    if got_tag != want_tag {
        fail(format!("{label}: pack_nbt mismatch"));
    }
    // Budget paths must agree byte for byte (values and names). Probing on a
    // clone keeps the timed containers' saved-form cache untouched, so the
    // timed loop measures the from-scratch pack path, not cache hits.
    let budget = Arc::new(SavedPaletteBudget::new(1 << 24));
    let probe = container.clone();
    for _ in 0..2 {
        if probe.pack_nbt(Some(&budget), name) != want_tag {
            fail(format!("{label}: budgeted pack_nbt mismatch"));
        }
    }
    // Reload the canonical form and compare every cell.
    let Some(reloaded) =
        PalettedContainer::from_packed(strategy, palette.clone(), data.as_deref()).ok()
    else {
        fail(format!("{label}: from_packed rejected the canonical form"));
    };
    let mut back = vec![0u32; entries];
    reloaded.unpack(&mut back);
    if back != vals {
        fail(format!("{label}: reloaded values differ"));
    }
    hasher.u32s(&palette);
    hasher.mix(&[bits]);
    if let Some(words) = &data {
        hasher.u64s(words);
    }
    hasher.tag(&got_tag);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut json = false;
    let mut small = false;
    let mut chunks: Option<usize> = None;
    let mut passes: Option<usize> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--small" => small = true,
            "--chunks" => {
                i += 1;
                chunks = args.get(i).and_then(|s| s.parse().ok());
                if chunks.is_none() {
                    eprintln!("--chunks needs a number");
                    return ExitCode::from(2);
                }
            }
            "--passes" => {
                i += 1;
                passes = args.get(i).and_then(|s| s.parse().ok());
                if passes.is_none() {
                    eprintln!("--passes needs a number");
                    return ExitCode::from(2);
                }
            }
            other => {
                eprintln!("unknown argument {other}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let chunks = chunks.unwrap_or(if small { 8 } else { 256 });
    let passes = passes.unwrap_or(if small { 8 } else { 40 });
    if chunks == 0 || passes == 0 {
        eprintln!("--chunks/--passes must be at least 1");
        return ExitCode::from(2);
    }

    // Fixture: each chunk is 24 block sections + 24 biome sections.
    let mut blocks: Vec<PalettedContainer> = Vec::with_capacity(chunks * 24);
    let mut biomes: Vec<PalettedContainer> = Vec::with_capacity(chunks * 24);
    for c in 0..chunks {
        for s in 0..24usize {
            blocks.push(make_blocks(s, (c * 24 + s) as u32));
            let vals = values(s + c, 64, (c * 24 + s) as u32);
            biomes.push(PalettedContainer::from_values(BIOMES, &vals));
        }
    }

    let mut hasher = Hasher(0xcbf2_9ce4_8422_2325, 0x8422_2325_cbf2_9ce4);
    for (n, c) in blocks.iter().enumerate() {
        check(c, BLOCKS, &format!("block {n}"), &mut hasher);
    }
    for (n, c) in biomes.iter().enumerate() {
        check(c, BIOMES, &format!("biome {n}"), &mut hasher);
    }
    let output_hash = hasher.hex();

    // Timed: pack_nbt(None) over a whole chunk workload, `passes` times.
    let run_pass = |blocks: &[PalettedContainer], biomes: &[PalettedContainer]| -> usize {
        let mut sink = 0usize;
        for c in blocks {
            let tag = c.pack_nbt(None, name);
            if let Tag::Compound(fields) = &tag {
                sink += fields.len();
            }
            black_box(tag);
        }
        for c in biomes {
            let tag = c.pack_nbt(None, name);
            if let Tag::Compound(fields) = &tag {
                sink += fields.len();
            }
            black_box(tag);
        }
        sink
    };
    black_box(run_pass(&blocks, &biomes)); // warmup, untimed
    let start = Instant::now();
    let mut sink = 0usize;
    for _ in 0..passes {
        sink += run_pass(&blocks, &biomes);
    }
    let elapsed_ns = start.elapsed().as_nanos() as f64;
    black_box(sink);
    let total_calls = (chunks * 48 * passes) as f64;
    let ns_per_chunk = elapsed_ns / (chunks * passes) as f64;
    let ns_per_section = elapsed_ns / total_calls;

    // Direct pack() over the block sections, for attribution in the report.
    let start = Instant::now();
    for _ in 0..passes {
        for c in &blocks {
            black_box(c.pack());
        }
    }
    let pack_ns_per_block_section =
        start.elapsed().as_nanos() as f64 / (chunks * 24 * passes) as f64;

    if json {
        println!(
            "{}",
            serde_json::json!({
                "benchmark": "section_pack",
                "output_hash": output_hash,
                "chunks": chunks,
                "passes": passes,
                "small": small,
                "ns_per_chunk": ns_per_chunk,
                "ns_per_section": ns_per_section,
                "pack_ns_per_block_section": pack_ns_per_block_section,
                "total_ns": elapsed_ns,
            })
        );
    } else {
        println!(
            "section_pack: {chunks} chunks x {passes} passes, ns_per_chunk={ns_per_chunk:.1} \
             ns_per_section={ns_per_section:.1} pack_ns_per_block_section={pack_ns_per_block_section:.1} \
             output_hash={output_hash}"
        );
    }
    ExitCode::SUCCESS
}
