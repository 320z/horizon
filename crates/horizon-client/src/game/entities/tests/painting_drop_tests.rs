//! `Painting.dropItem` sets the dropped item's `CUSTOM_NAME` to the painting's
//! `getCustomName`, which `HangingEntityItem.useOn`'s `createDefaultStackConfig`
//! copied from the placing stack: a renamed painting comes back renamed, however
//! it breaks.
use super::super::*;
use horizon_client::chunk::Chunk;
use horizon_client::items::ItemStack;
use horizon_core::nbt::Tag;
use horizon_core::position::ChunkPos;
use std::sync::Arc;

fn game() -> Game<'static> {
    let root = std::path::PathBuf::from(
        std::env::var_os("HORIZON_TEST_RESOURCES")
            .expect("set HORIZON_TEST_RESOURCES to prepared resources"),
    );
    let settings = Settings::default();
    let loaded = load_resources(
        horizon_assets::resource_source::ResourceRoot::directory(root.clone()),
        Vec::new(),
        None,
        &root,
        &settings,
        std::time::Instant::now(),
        false,
        crate::game::execution_role::ExecutionRole::IntegratedServer,
        &Progress::new(),
        &mut |_, _| unreachable!(),
    )
    .unwrap();
    let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
    options.resources = root.clone();
    options.execution_role = execution_role::ExecutionRole::IntegratedServer;
    let res: &'static _ = Box::leak(Box::new(loaded.resources));
    let mut game = Game::new(
        res,
        loaded.pack,
        loaded.gui.unwrap(),
        options,
        settings,
        Audio::silent(&horizon_assets::resource_source::ResourceSource::directory(
            root.to_path_buf(),
        )),
        None,
    )
    .unwrap();
    game.build_registries();
    game.set_allow_commands(true);
    game.world
        .chunks
        .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
    game.block_ticks
        .add_empty_chunk(ChunkPos::new(0, 0))
        .unwrap();
    assert!(game.run_command("forceload add 0 0"));
    assert!(game.run_command("fill 0 199 0 15 199 15 stone"));
    assert!(game.run_command("setblock 4 200 4 stone"));
    game
}

/// The south face of the stone block at 4 200 4: the painting hangs at 4 200 5.
fn wall_hit() -> Hit {
    Hit {
        pos: [4, 200, 4],
        face: [0, 0, 1],
        point: [4.5, 200.5, 5.0],
        inside: false,
    }
}

/// `/give @s minecraft:painting[minecraft:custom_name='"Mona"']`.
fn named_stack() -> ItemStack {
    let mut stack = ItemStack::new("minecraft:painting", 1);
    stack.data_mut().custom_name = Some(Tag::String("Mona".into()));
    stack
}

/// Hang one painting on the wall at 4 200 4, then switch to survival with
/// nothing dropped yet.
fn hang(game: &mut Game<'static>, stack: &ItemStack) {
    game.paintings.clear();
    game.dropped.clear();
    game.creative = true;
    assert!(game.place_painting(&wall_hit(), stack));
    assert_eq!(game.paintings.len(), 1, "the painting hangs on the wall");
    game.creative = false;
}

fn dropped_name(game: &Game<'static>) -> Option<String> {
    assert_eq!(game.dropped.len(), 1, "the painting drops one item");
    assert_eq!(&*game.dropped[0].stack.item, "minecraft:painting");
    game.dropped[0].stack.custom_name()
}

/// A survival player's punch, a blast and a lost wall (the 100-tick
/// `BlockAttachedEntity.tick` check) all drop the painting under its name; an
/// unnamed painting drops an unnamed item.
#[test]
#[ignore = "daily"]
fn a_renamed_painting_drops_its_item_under_its_name() {
    let mut game = game();

    hang(&mut game, &named_stack());
    assert!(game.break_painting(0, true));
    assert_eq!(dropped_name(&game).as_deref(), Some("Mona"), "a punch");

    hang(&mut game, &named_stack());
    let (lo, hi) = game.paintings[0].bounds();
    let centre = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
    game.server_explode(
        centre,
        2.0,
        super::super::explosion::BlockInteraction::Keep,
        false,
    )
    .unwrap();
    assert!(game.paintings.is_empty(), "the blast breaks the painting");
    assert_eq!(dropped_name(&game).as_deref(), Some("Mona"), "a blast");

    hang(&mut game, &named_stack());
    assert!(game.run_command("setblock 4 200 4 air strict"));
    game.paintings[0].check_interval = 100;
    game.tick_paintings();
    assert!(game.paintings.is_empty(), "the painting loses its wall");
    assert_eq!(dropped_name(&game).as_deref(), Some("Mona"), "a lost wall");

    assert!(game.run_command("setblock 4 200 4 stone"));
    hang(&mut game, &ItemStack::new("minecraft:painting", 1));
    assert!(game.break_painting(0, true));
    assert_eq!(dropped_name(&game), None, "an unnamed painting");
}

/// Sets (or clears) the painting's saved `Invulnerable` flag in place,
/// keeping the rest of its saved data (its `CustomName`).
fn set_invulnerable(game: &mut Game<'static>, id: u32, on: bool) {
    let mut raw = game
        .persist
        .raw
        .get(&id)
        .cloned()
        .unwrap_or_else(|| Tag::Compound(Default::default()));
    if let Tag::Compound(map) = &mut raw {
        if on {
            map.insert("Invulnerable".into(), Tag::Byte(1));
        } else {
            map.remove(&"Invulnerable".into());
        }
    }
    game.persist.raw.insert(id, raw);
}

/// `BlockAttachedEntity.hurtServer`: `isInvulnerableToBase` refuses a blast
/// of a saved-`Invulnerable` painting; unflagged, the same blast breaks it.
#[test]
#[ignore = "daily"]
fn an_invulnerable_painting_survives_a_blast() {
    let mut game = game();
    hang(&mut game, &named_stack());
    let id = game.paintings[0].id;
    set_invulnerable(&mut game, id, true);
    let (lo, hi) = game.paintings[0].bounds();
    let centre = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
    game.server_explode(
        centre,
        2.0,
        super::super::explosion::BlockInteraction::Keep,
        false,
    )
    .unwrap();
    assert_eq!(game.paintings.len(), 1, "the blast leaves it");
    assert!(game.dropped.is_empty(), "and drops nothing");

    set_invulnerable(&mut game, id, false);
    game.server_explode(
        centre,
        2.0,
        super::super::explosion::BlockInteraction::Keep,
        false,
    )
    .unwrap();
    assert!(game.paintings.is_empty(), "unflagged, the blast breaks it");
    assert_eq!(
        dropped_name(&game).as_deref(),
        Some("Mona"),
        "and drops it named"
    );
}

/// `Entity.checkBelowWorld`: a painting more than 64 blocks under the level
/// floor is discarded silently on the next tick, without waiting for the
/// 100-tick check and without dropping.
#[test]
#[ignore = "daily"]
fn a_painting_below_the_world_is_discarded_without_a_drop() {
    let mut game = game();
    hang(&mut game, &named_stack());
    // The overworld's floor is -64, so the line is -128.
    game.paintings[0].pos[1] = -200;
    game.tick_paintings();
    assert!(
        game.paintings.is_empty(),
        "below the line it is gone at once"
    );
    assert!(game.dropped.is_empty(), "and no drop");
}
