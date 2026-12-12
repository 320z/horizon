//! `ThrownEgg.onHit` and `ThrownEnderpearl.onHit` snap what they spawn:
//! the chick takes the egg's yaw with pitch 0, the endermite takes its
//! owner's yaw and pitch, and a pearl still on its own portal cooldown
//! leaves that cooldown on its owner.
use super::*;
use crate::game::native_entity_refs::tests::with_game;

/// The first seed whose level random opens with a roll satisfying `opens`.
fn seed_opening_with(game: &Game<'_>, opens: impl Fn(&mut horizon_core::random::LevelRandom) -> bool) -> i64 {
    for seed in 0..10_000i64 {
        let mut probe = game.world.random.clone();
        probe.set_seed(seed);
        if opens(&mut probe) {
            return seed;
        }
    }
    panic!("no seed in range opens as asked");
}

/// A thrown egg that hatches (`nextInt(8) == 0`, then one chick) drops its
/// chick facing the way the egg flew: `snapTo(pos, getYRot(), 0)`.
#[test]
#[ignore = "daily"]
fn an_egg_chick_faces_the_way_the_egg_flew() {
    with_game(|game| {
        let seed = seed_opening_with(game, |r| {
            r.next_int_bound(8).unwrap_or(1) == 0 && r.next_int_bound(32).unwrap_or(0) != 0
        });
        game.world.random.set_seed(seed);
        let mut egg = Projectile::new(
            ProjectileKind::Egg,
            Vec3::new(6.0, 75.0, 6.0),
            None,
        );
        egg.yaw = 123.0;
        egg.previous_yaw = 123.0;
        game.projectile_hit(
            &egg,
            Hit::Block {
                pos: [6, 75, 6],
                at: egg.position,
                face: [0, 1, 0],
            },
        )
        .unwrap();
        let chick = game
            .mobs
            .iter()
            .find(|m| m.kind.id == "minecraft:chicken")
            .expect("the hatched chick joined the world");
        assert_eq!(chick.yaw, 123.0, "the chick faces the egg's yaw");
        assert_eq!(chick.body_yaw, 123.0);
        assert_eq!(chick.head_yaw, 123.0);
        assert_eq!(chick.head_pitch, 0.0, "snapTo's pitch is 0");
    });
}

/// A pearl that lands its 5% mite roll (`nextFloat() < 0.05`) leaves the
/// mite at the thrower's feet turned the thrower's way:
/// `snapTo(owner pos, owner yRot, owner xRot)`.
#[test]
#[ignore = "daily"]
fn a_pearl_endermite_snaps_to_the_throwers_rotation() {
    use horizon_client::motion::PlayerMotion;
    with_game(|game| {
        let from = Vec3::new(0.5, 65.0, 0.5);
        game.player = Some(PlayerMotion::new(game.motion, from).unwrap());
        game.yaw = -42.5;
        game.pitch = 33.0;
        game.ui.difficulty = 2;
        let seed = seed_opening_with(game, |r| r.next_float() < 0.05);
        game.world.random.set_seed(seed);
        let mut pearl = Projectile::new(
            ProjectileKind::EnderPearl,
            Vec3::new(6.0, 75.0, 6.0),
            Some(Who::Player),
        );
        pearl.previous = Vec3::new(6.0, 75.0, 6.0);
        game.projectile_hit(
            &pearl,
            Hit::Block {
                pos: [6, 75, 6],
                at: pearl.position,
                face: [0, 1, 0],
            },
        )
        .unwrap();
        let mite = game
            .mobs
            .iter()
            .find(|m| m.kind.id == "minecraft:endermite")
            .expect("the pearl left an endermite");
        assert_eq!(mite.position, from, "the mite stands where the thrower stood");
        assert_eq!(mite.yaw, -42.5, "the mite takes the thrower's yaw");
        assert_eq!(mite.body_yaw, -42.5);
        assert_eq!(mite.head_yaw, -42.5);
        assert_eq!(mite.head_pitch, 33.0, "the mite takes the thrower's pitch");
        assert_eq!(mite.previous_head_pitch, 33.0);
    });
}

/// `ThrownEnderpearl`: `if (isOnPortalCooldown()) owner.setPortalCooldown()`
/// — a pearl carrying a portal cooldown hands its owner the player's delay
/// (10), and a pearl without one leaves the owner alone.
#[test]
#[ignore = "daily"]
fn a_cooling_pearl_leaves_its_portal_cooldown_on_the_owner() {
    use horizon_client::motion::PlayerMotion;
    with_game(|game| {
        let from = Vec3::new(0.5, 65.0, 0.5);
        game.player = Some(PlayerMotion::new(game.motion, from).unwrap());
        game.ui.difficulty = 0;
        let throw_pearl = |game: &mut Game<'_>| {
            let mut pearl = Projectile::new(
                ProjectileKind::EnderPearl,
                Vec3::new(6.0, 75.0, 6.0),
                Some(Who::Player),
            );
            pearl.previous = Vec3::new(6.0, 75.0, 6.0);
            let id = pearl.id;
            game.projectile_hit(
                &pearl,
                Hit::Block {
                    pos: [6, 75, 6],
                    at: pearl.position,
                    face: [0, 1, 0],
                },
            )
            .unwrap();
            id
        };
        // No cooldown on the pearl: the owner gains none.
        throw_pearl(game);
        assert_eq!(game.portals.player.cooldown, 0);
        // The pearl on a cooldown of 2 (a projectile's delay): the owner
        // takes the player's 10.
        let mut pearl = Projectile::new(
            ProjectileKind::EnderPearl,
            Vec3::new(6.0, 75.0, 6.0),
            Some(Who::Player),
        );
        pearl.previous = Vec3::new(6.0, 75.0, 6.0);
        game.portals.entities.insert(
            pearl.id,
            horizon_client::nether_portal::PortalState {
                cooldown: 2,
                process: None,
            },
        );
        game.projectile_hit(
            &pearl,
            Hit::Block {
                pos: [6, 75, 6],
                at: pearl.position,
                face: [0, 1, 0],
            },
        )
        .unwrap();
        assert_eq!(
            game.portals.player.cooldown, 10,
            "the cooling pearl leaves the player's delay on its owner"
        );
    });
}
