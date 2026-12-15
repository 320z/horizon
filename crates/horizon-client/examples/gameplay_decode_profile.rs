//! Profile the two mandatory passes over gameplay-facts.json independently.
//! Build with `cargo build --release -p horizon-client --example gameplay_decode_profile`.
//! Each invocation runs one phase in a separate process for CPU/RSS measurements.
extern crate horizon_client_lib as horizon_client;
#[allow(
    dead_code,
    reason = "this fixture shares another one's source and uses part of it"
)]
#[path = "../../horizon-items/src/blocks/decode.rs"]
mod decode;

use std::{hint::black_box, path::Path, time::Instant};

// The included private decoder expects the parent crate Result alias.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let root = args.next().ok_or("expected resource directory")?;
    let mode = args.next().ok_or("expected validate or typed")?;
    if mode != "validate" && mode != "typed" {
        return Err("expected validate or typed".into());
    }
    let total = Instant::now();
    let bytes = std::fs::read(Path::new(&root).join("gameplay-facts.json"))?;
    let started = Instant::now();
    enum Parsed<'a> {
        Validate,
        Typed(decode::Gameplay<'a>),
    }
    let parsed = if mode == "validate" {
        let parsed: decode::Validate = serde_json::from_slice(&bytes)?;
        black_box(parsed);
        Parsed::Validate
    } else {
        let parsed: decode::Gameplay<'_> = serde_json::from_slice(&bytes)?;
        black_box(&parsed);
        Parsed::Typed(parsed)
    };
    println!("phase_ms={:.3}", started.elapsed().as_secs_f64() * 1000.0);
    println!("total_ms={:.3}", total.elapsed().as_secs_f64() * 1000.0);
    if std::env::var_os("GAMEPLAY_DECODE_HASH").is_some() {
        match &parsed {
            Parsed::Validate => println!("hash=validate"),
            Parsed::Typed(gameplay) => println!("hash={:016x}", state_hash(gameplay)),
        }
    }
    Ok(())
}

fn fnv(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    *hash ^= 0xff;
    *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
}

fn fnv_text(hash: &mut u64, value: &Option<std::borrow::Cow<'_, str>>) {
    match value {
        Some(s) => fnv(hash, s.as_bytes()),
        None => fnv(hash, b""),
    }
}

/// FNV-1a over every decoded field, in entry order; runs only when
/// `GAMEPLAY_DECODE_HASH` is set, after the timed prints.
fn state_hash(gameplay: &decode::Gameplay<'_>) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    match &gameplay.states.0 {
        None => fnv(&mut hash, b"none"),
        Some(entries) => {
            fnv(&mut hash, &entries.len().to_le_bytes());
            for e in entries {
                fnv(&mut hash, &e.id.unwrap_or(u64::MAX).to_le_bytes());
                fnv(&mut hash, e.emission.to_string().as_bytes());
                fnv(&mut hash, &[u8::from(e.dynamic_light)]);
                fnv(&mut hash, e.dampening.to_string().as_bytes());
                for flag in [
                    e.skylight_down,
                    e.shape_occlusion,
                    e.can_occlude,
                    e.solid_render,
                    e.requires_tool,
                    e.replaceable,
                    e.random_ticks,
                    e.block_entity,
                    e.liquid,
                    e.ignited_by_lava,
                ] {
                    fnv(&mut hash, &[u8::from(flag)]);
                }
                fnv(&mut hash, e.hardness.to_string().as_bytes());
                fnv_text(&mut hash, &e.push);
                fnv_text(&mut hash, &e.render_shape);
                fnv(&mut hash, &[u8::from(e.no_destroy_overlay)]);
                fnv(&mut hash, &[u8::from(e.full_collision)]);
                fnv(&mut hash, &e.friction.to_bits().to_le_bytes());
                fnv(&mut hash, &e.explosion_resistance.to_bits().to_le_bytes());
                fnv_text(&mut hash, &e.item);
                fnv_text(&mut hash, &e.pick_item);
                fnv(&mut hash, &e.sound.volume.to_bits().to_le_bytes());
                fnv(&mut hash, &e.sound.pitch.to_bits().to_le_bytes());
                fnv_text(&mut hash, &e.sound.r#break.id);
                fnv_text(&mut hash, &e.sound.step.id);
                fnv_text(&mut hash, &e.sound.place.id);
                fnv_text(&mut hash, &e.sound.hit.id);
                fnv_text(&mut hash, &e.sound.fall.id);
                fnv(&mut hash, &[u8::from(e.offset)]);
                fnv(&mut hash, &[e.outline_offset.map_or(2, u8::from)]);
                fnv(&mut hash, &e.map_color.unwrap_or(u64::MAX).to_le_bytes());
                match e.outline {
                    Some(raw) => fnv(&mut hash, raw.get().as_bytes()),
                    None => fnv(&mut hash, b""),
                }
                match e.outline_edges {
                    Some(raw) => fnv(&mut hash, raw.get().as_bytes()),
                    None => fnv(&mut hash, b""),
                }
            }
        }
    }
    hash
}
