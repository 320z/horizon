use super::*;
use crate::game::is_game_master_block;

impl Game<'_> {
    /// `MultiPlayerGameMode.destroyBlock`: the predicted break.
    pub(super) fn predict_break(&mut self, pos: [i32; 3], state: BlockStateId, sequence: i32) {
        // `oldBlock instanceof GameMasterBlock && !player.canUseGameMasterBlocks()`: a command,
        // structure, jigsaw or test block stays, with no sound or particles, before
        // playerWillDestroy and setBlock. The caller's action still goes to the server, which
        // refuses it the same way.
        if is_game_master_block(&self.res.facts().get(state).name)
            && !self.can_use_game_master_blocks()
        {
            self.mining = None;
            return;
        }
        self.player_broke_block(state);
        // BlockStatePredictionHandler.retainKnownServerState.
        let here = self.player_position();
        if let Some(r) = self.remote.as_mut() {
            r.predictions
                .entry(pos)
                .and_modify(|p| p.sequence = sequence)
                .or_insert(Prediction {
                    sequence,
                    state: state.0 as i32,
                    player_pos: here,
                });
        }
        // Block.playerWillDestroy's destroy event (particles and the break
        // sound), which BaseFireBlock skips: the server's extinguish sound
        // is all a player hears.
        if !self.res.facts().get(state).has_class("BaseFireBlock") {
            self.play_break_sound(pos, state);
            self.destroy_particles(pos, state);
        }
        // `level.setBlock(pos, fluidState.createLegacyBlock(), 11)`: a waterlogged block,
        // kelp or seagrass leaves its water, the state the server's update will carry.
        let behaviours = self.res.behaviours();
        let left = behaviours.legacy_block(behaviours.fluid(state));
        let wrote =
            self.with_player_block_edit(|g| g.world.set(pos[0], pos[1], pos[2], left).is_ok());
        if wrote {
            self.world.block_entities.remove(&(pos[0], pos[1], pos[2]));
            self.client_block_written(pos, state, left, true);
        }
        self.mining = None;
    }

    /// `RedStoneOreBlock.attack` on this client: `interact` lights an unlit
    /// ore locally (`setBlockAndUpdate(state.with(LIT, true))`) after the
    /// dust. Recorded as predicted under the START sequence, so the ack
    /// restores the server's state when the break was refused.
    pub(super) fn predict_redstone_ore_lit(
        &mut self,
        pos: [i32; 3],
        state: BlockStateId,
        seq: i32,
    ) {
        if !matches!(
            &*self.block_name(pos),
            "minecraft:redstone_ore" | "minecraft:deepslate_redstone_ore"
        ) {
            return;
        }
        let registry = self.pack.assets.registry;
        let Some(mut lit) = registry.state(state).cloned() else {
            return;
        };
        if lit.properties.get("lit").map(String::as_str) == Some("true") {
            return;
        }
        lit.properties.insert("lit".into(), "true".into());
        if let Ok(lit_state) = registry.resolve(&lit) {
            let at = horizon_core::position::BlockPos::new(pos[0], pos[1], pos[2]);
            self.predict_blocks(&vec![(at, lit_state)], seq);
        }
    }
}
