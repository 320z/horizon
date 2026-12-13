package dev.horizonlab.parity;

import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.particles.ParticleOptions;
import net.minecraft.util.RandomSource;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.Vec3;

/**
 * Checks the shipped onPlace methods on a powered client level, without a game
 * window, and what a redstone ore attack leaves on that client: dust, then the
 * lit state set locally (never for an already lit ore, and never from a
 * right-click use on the client, which is particles only).
 */
public final class VanillaClientRedstonePreviewOracle {
    static final class World extends ClientLevel {
        BlockState stored;
        List<BlockState> sets;
        int particles;
        RandomSource random;

        World() { super(null, null, null, null, 0, 0, null, false, 0, 0); }
        @Override public boolean isClientSide() { return true; }
        @Override public boolean hasNeighborSignal(BlockPos pos) { return true; }
        @Override public BlockState getBlockState(BlockPos pos) {
            return pos.equals(BlockPos.ZERO) ? stored : Blocks.AIR.defaultBlockState();
        }
        @Override public boolean setBlock(BlockPos pos, BlockState state, int flags, int recursionLeft) {
            if (pos.equals(BlockPos.ZERO)) {
                sets.add(state);
                stored = state;
            }
            return true;
        }
        @Override public void addParticle(ParticleOptions options, double x, double y, double z,
                double xSpeed, double ySpeed, double zSpeed) {
            particles++;
        }
        @Override public RandomSource getRandom() { return random; }
        @Override public boolean removeBlock(BlockPos pos, boolean moved) {
            throw new AssertionError("client placement must not remove powered TNT");
        }
        @Override public void blockEvent(BlockPos pos, Block block, int event, int direction) {
            throw new AssertionError("client placement must not start a piston move");
        }
    }

    static World world(java.lang.reflect.Method allocate, BlockState stored) throws Exception {
        var world = (World) allocate.invoke(null, World.class);
        // allocateInstance runs no constructor and no field initializers.
        world.stored = stored;
        world.sets = new ArrayList<>();
        world.random = RandomSource.create(0L);
        return world;
    }

    static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) throws Exception {
        net.minecraft.SharedConstants.tryDetectVersion();
        net.minecraft.server.Bootstrap.bootStrap();
        var field = Class.forName("sun.misc.Unsafe").getDeclaredField("theUnsafe");
        field.setAccessible(true);
        var unsafe = field.get(null);
        var allocate = unsafe.getClass().getMethod("allocateInstance", Class.class);
        for (var block : List.of(Blocks.TNT, Blocks.PISTON, Blocks.STICKY_PISTON)) {
            var world = world(allocate, Blocks.AIR.defaultBlockState());
            block.defaultBlockState().onPlace(world, BlockPos.ZERO, Blocks.AIR.defaultBlockState(), false);
        }
        for (var block : List.of(Blocks.REDSTONE_ORE, Blocks.DEEPSLATE_REDSTONE_ORE)) {
            for (boolean lit : List.of(false, true)) {
                var state = block.defaultBlockState().setValue(BlockStateProperties.LIT, lit);
                var world = world(allocate, state);
                state.attack(world, BlockPos.ZERO, null);
                check(world.particles > 0, block + " attack must spawn the redstone dust");
                if (lit) {
                    check(world.sets.isEmpty(), "attacking a lit " + block + " must not set it again");
                } else {
                    var expected = state.setValue(BlockStateProperties.LIT, true);
                    check(world.sets.equals(List.of(expected)),
                            "attacking unlit " + block + " must set it lit once, got " + world.sets);
                }
            }
            // useItemOn on the client is particles only: the ore is not lit.
            var state = block.defaultBlockState();
            var world = world(allocate, state);
            state.useItemOn(new ItemStack(Items.STICK), world, null, InteractionHand.MAIN_HAND,
                    new BlockHitResult(new Vec3(0.5, 0.5, 1.5), Direction.NORTH, BlockPos.ZERO, false));
            check(world.particles > 0, "using " + block + " on the client must spawn the dust");
            check(world.sets.isEmpty(), "using unlit " + block + " on the client must not light it");
        }
    }
}
