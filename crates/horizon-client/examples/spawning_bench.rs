//! Natural-spawn validation and fresh-chunk surface costs, no prepared
//! resources needed. Two phases in one run:
//!
//! - `validation`: `is_spawn_position_ok` then `check_spawn_rules` (the
//!   order `spawn_selection::valid_position_for_type` uses) over a rotating
//!   set of species/positions on a synthetic level, one RNG stream. Prints
//!   the state-read count and a checksum that includes the next RNG draw,
//!   so a branch must answer and draw exactly as the base did.
//! - `surface`: every column of freshly built chunks through
//!   `Chunk::world_surface` and `Chunk::motion_blocking`, whose first read
//!   primes the chunk's heightmap (the explore/spread case: new chunks
//!   constantly primed). Prints a height checksum.
//!
//!     cargo run --release -p horizon-client --example spawning_bench -- [validation_iters] [chunks]
extern crate horizon_client_lib as horizon_client;

use horizon_client::{
    blocks::{BlockFacts, Fluid, RenderShape, Sounds, StateFacts},
    chunk::{Chunk, ColumnLayout, Section},
    mobs::{
        Species,
        data::MobData,
        spawn_rules::{self, Reason, SpawnLevel},
    },
};
use horizon_core::random::{LegacyRandom, RandomSource};
use horizon_world::{dimension_type::DimensionFacts, registry::BlockStateId};
use std::{cell::Cell, hint::black_box, sync::Arc, time::Instant};

const AIR: BlockStateId = BlockStateId(0);
const GRASS: BlockStateId = BlockStateId(1);
const STONE: BlockStateId = BlockStateId(2);
const WATER: BlockStateId = BlockStateId(3);
const LAVA: BlockStateId = BlockStateId(4);
const LEAVES: BlockStateId = BlockStateId(5);
const MAGMA: BlockStateId = BlockStateId(6);
const WART: BlockStateId = BlockStateId(7);

fn facts(name: &str, fluid: Fluid, full: bool) -> StateFacts {
    let sound: Arc<str> = Arc::from("");
    StateFacts {
        name: Arc::from(name),
        emission: 0,
        dynamic_light: false,
        dampening: 0,
        skylight_down: true,
        shape_occlusion: false,
        can_occlude: full,
        solid_render: full,
        hardness: 1.0,
        requires_tool: false,
        replaceable: !full,
        random_ticks: false,
        block_entity: false,
        render_shape: RenderShape::Model,
        destroy_overlay: true,
        full_collision: full,
        friction: 0.6,
        explosion_resistance: 1.0,
        item: Arc::from(name),
        pick_item: Arc::from(name),
        sounds: Sounds {
            volume: 1.0,
            pitch: 1.0,
            break_sound: sound.clone(),
            step: sound.clone(),
            place: sound.clone(),
            hit: sound.clone(),
            fall: sound,
        },
        fluid,
        fluid_level: 0,
        fluid_falling: false,
        waterlogged: false,
        random_offset: false,
        outline_offset: false,
        legacy_solid: full,
        sturdy_full: 0,
        classes: Arc::from([]),
        outline: Arc::from([]),
        outline_edges: Arc::from([]),
        map_color: 0,
    }
}

/// A synthetic level: rolling grass/stone terrain at y~64, a water column,
/// a lava pocket, leaves over some grass, magma and nether wart patches.
struct Level {
    facts: BlockFacts,
    data: MobData,
    reads: Cell<u64>,
}
impl Level {
    fn surface(&self, x: i32, z: i32) -> i32 {
        64 + ((x.wrapping_mul(31).wrapping_add(z.wrapping_mul(17)) % 7) + 7) % 7 - 3
    }
    fn at(&self, x: i32, y: i32, z: i32) -> BlockStateId {
        let h = self.surface(x, z);
        let column = ((x as u32) ^ (z as u32).rotate_left(8)) % 64;
        if column == 3 && y == h {
            return WATER;
        }
        if column == 9 && (h..h + 3).contains(&y) {
            return LAVA;
        }
        if column == 17 && y == h {
            return MAGMA;
        }
        if column == 23 && y == h {
            return WART;
        }
        if y < h - 1 {
            STONE
        } else if y == h - 1 {
            GRASS
        } else if y == h && column % 5 == 0 {
            LEAVES
        } else if y == h && column == 40 {
            WATER
        } else {
            AIR
        }
    }
}
impl SpawnLevel for Level {
    fn state(&self, x: i32, y: i32, z: i32) -> BlockStateId {
        self.reads.set(self.reads.get() + 1);
        self.at(x, y, z)
    }
    fn facts(&self) -> &BlockFacts {
        &self.facts
    }
    fn mob_data(&self) -> &MobData {
        &self.data
    }
    fn block_tag(&self, tag: &str, block: &str) -> bool {
        match tag {
            "minecraft:animals_spawnable_on" | "minecraft:bats_spawnable_on" => {
                block == "minecraft:grass_block" || block == "minecraft:stone"
            }
            "minecraft:sand" => block == "minecraft:stone",
            _ => false,
        }
    }
    fn biome_tag(&self, _tag: &str, _x: i32, _y: i32, _z: i32) -> bool {
        false
    }
    fn sky_light(&self, x: i32, y: i32, _z: i32) -> i32 {
        if y >= self.surface(x, _z) { 15 } else { 3 }
    }
    fn block_light(&self, _x: i32, _y: i32, _z: i32) -> i32 {
        0
    }
    fn sky_darken(&self) -> i32 {
        0
    }
    fn thundering(&self) -> bool {
        false
    }
    fn sea_level(&self) -> i32 {
        63
    }
    fn world_surface(&self, x: i32, z: i32) -> i32 {
        let mut y = 319;
        while y > -64 && self.at(x, y, z) == AIR {
            y -= 1;
        }
        y + 1
    }
    fn peaceful(&self) -> bool {
        false
    }
    fn dimension_type(&self) -> &DimensionFacts {
        DimensionFacts::vanilla("minecraft:overworld").unwrap()
    }
    fn surface_slime_chance(&self, _x: i32, _y: i32, _z: i32) -> f32 {
        0.0
    }
    fn world_seed(&self) -> i64 {
        987_234_911
    }
    fn player_near(&self, _x: f64, _y: f64, _z: f64, _d: f64) -> bool {
        false
    }
}

fn validation(iters: u32) -> (u64, u64, u64) {
    let facts = BlockFacts {
        states: vec![
            facts("minecraft:air", Fluid::None, false),
            facts("minecraft:grass_block", Fluid::None, true),
            facts("minecraft:stone", Fluid::None, true),
            facts("minecraft:water", Fluid::Water, false),
            facts("minecraft:lava", Fluid::Lava, false),
            facts("minecraft:oak_leaves", Fluid::None, false),
            facts("minecraft:magma_block", Fluid::None, true),
            facts("minecraft:nether_wart_block", Fluid::None, true),
        ],
        air: AIR,
        woods: Default::default(),
        sign_texts: Default::default(),
        experience: Default::default(),
    };
    let data = MobData::fallback(&facts);
    let level = Level {
        facts,
        data,
        reads: Cell::new(0),
    };
    let kinds: [(&str, Species); 12] = [
        ("minecraft:zombie", Species::Zombie),
        ("minecraft:pig", Species::Pig),
        ("minecraft:bat", Species::Bat),
        ("minecraft:tropical_fish", Species::TropicalFish),
        ("minecraft:strider", Species::Strider),
        ("minecraft:hoglin", Species::Hoglin),
        ("minecraft:zombified_piglin", Species::ZombifiedPiglin),
        ("minecraft:slime", Species::Slime),
        ("minecraft:cod", Species::Cod),
        ("minecraft:guardian", Species::Guardian),
        ("minecraft:drowned", Species::Drowned),
        ("minecraft:chicken", Species::Chicken),
    ];
    let mut random = LegacyRandom::new(0x5eed);
    let mut checksum: u64 = 0;
    let start = Instant::now();
    for i in 0..iters {
        let (entity, species) = kinds[(i as usize) % kinds.len()];
        let x = (i.wrapping_mul(37) % 128) as i32 - 64;
        let z = (i.wrapping_mul(91) % 128) as i32 - 64;
        let y = 60 + (i % 13) as i32;
        let ok = spawn_rules::is_spawn_position_ok(entity, species, &level, x, y, z)
            && spawn_rules::check_spawn_rules(
                entity,
                species,
                &level,
                Reason::Natural,
                &mut random,
                [x, y, z],
            );
        checksum = checksum.wrapping_add(ok as u64);
        checksum = checksum.wrapping_mul(1_000_003).wrapping_add(u64::from(ok));
    }
    let elapsed = start.elapsed();
    // The next draw is part of the checksum: the branch must draw exactly
    // as many times, in the same order, as the base.
    checksum = checksum.wrapping_add(random.next_int() as u64);
    println!(
        "validation iters={iters} seconds={:.3} ns_per_check={:.1} state_reads={} checksum={checksum}",
        elapsed.as_secs_f64(),
        elapsed.as_nanos() as f64 / f64::from(iters.max(1)),
        level.reads.get(),
    );
    (checksum, level.reads.get(), elapsed.as_nanos() as u64)
}

fn surface(chunks: u32) -> u64 {
    let layout = ColumnLayout::VANILLA;
    let mut built: Vec<Chunk> = Vec::with_capacity(chunks as usize);
    for c in 0..chunks {
        let seed = c as i32 * 7919 + 13;
        let mut sections: Vec<Section> = Vec::with_capacity(layout.sections());
        for s in 0..layout.sections() {
            let base = -64 + s as i32 * 16;
            let mut values = [0u32; 4096];
            for dy in 0..16 {
                let wy = base + dy;
                for lz in 0..16 {
                    for lx in 0..16 {
                        let h = 64 + (((lx * 7 + lz * 13 + seed) % 9) + 9) % 9 - 4;
                        let v = if wy < h - 1 {
                            1
                        } else if wy == h - 1 {
                            2
                        } else if wy == h && (lx + lz) % 5 == 0 {
                            3
                        } else {
                            0
                        };
                        values[(dy as usize) << 8 | (lz as usize) << 4 | lx as usize] = v;
                    }
                }
            }
            let mut section = Section::default();
            section.blocks = Section::from_blocks(&values);
            sections.push(section);
        }
        built.push(Chunk::from_sections(
            c as i32,
            (c as i32) * 3,
            layout,
            &mut sections,
        ));
    }
    let mut checksum: u64 = 0;
    let start = Instant::now();
    for chunk in &built {
        for lz in 0..16 {
            for lx in 0..16 {
                let world_x = chunk.x * 16 + lx;
                let world_z = chunk.z * 16 + lz;
                let top = chunk.world_surface(world_x, world_z, |id| id == 0);
                let motion = chunk.motion_blocking(world_x, world_z, |id| id != 0 && id != 3);
                checksum = checksum
                    .wrapping_mul(1_000_003)
                    .wrapping_add(top as u64)
                    .wrapping_add(motion as u64);
            }
        }
    }
    let elapsed = start.elapsed();
    println!(
        "surface chunks={chunks} seconds={:.3} ns_per_chunk={:.1} checksum={checksum}",
        elapsed.as_secs_f64(),
        elapsed.as_nanos() as f64 / f64::from(chunks.max(1)),
    );
    checksum
}

fn main() {
    let mut args = std::env::args().skip(1);
    let iters: u32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(300_000);
    let chunks: u32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(512);
    let (v, _, _) = validation(iters);
    let s = surface(chunks);
    black_box((v, s));
}
