"""Vehicle command transitions compared against vanilla's integrated server."""


def passenger_teleports(cmd, setup):
    """#9335: nested passengers keep their offsets, turns and destination level."""
    vehicle = '@e[tag=tp_tree_vehicle,limit=1]'
    rider = '@e[tag=tp_tree_rider,limit=1]'
    child = '@e[tag=tp_tree_child,limit=1]'
    ops = setup('/forceload add 0 0', '/execute in minecraft:the_nether run tp @s 8.5 230 8.5')
    ops.append({'op': 'settle'})
    ops += setup('/forceload add 0 0', '/execute in minecraft:overworld run tp @s 8.5 230 8.5')
    ops.append({'op': 'settle'})
    for kind in ('horse', 'oak_boat', 'minecart'):
        ops += setup('/kill @e[type=!player]',
            f'/summon {kind} 2.5 210 2.5 '
            '{NoAI:1b,NoGravity:1b,Tags:["tp_tree_vehicle"],'
            'Passengers:[{id:"minecraft:pig",NoAI:1b,NoGravity:1b,Tags:["tp_tree_rider"],'
            'Passengers:[{id:"minecraft:chicken",NoAI:1b,NoGravity:1b,Tags:["tp_tree_child"]}]}]}',
            f'/rotate {vehicle} 10 20', f'/rotate {rider} 40 -30', f'/rotate {child} -20 50')
        for destination in ('8 215 8 90 80', '~1 ~1 ~1 ~90 ~100', '3 211 3'):
            ops.append(cmd(f'/tp {vehicle} {destination}'))
            for entity in (vehicle, rider, child):
                for field in ('Pos', 'Rotation'):
                    ops.append(cmd(f'/data get entity {entity} {field}', expect_result=3 if field == 'Pos' else 2))
        for dimension in ('the_nether', 'overworld'):
            ops.append(cmd(f'/execute in minecraft:{dimension} run tp {vehicle} 5 215 5 30 40'))
            for entity in (vehicle, rider, child):
                for field in ('Pos', 'Rotation'):
                    ops.append(cmd(f'/execute in minecraft:{dimension} run data get entity {entity} {field}',
                                   expect_result=3 if field == 'Pos' else 2))
            for entity in (rider, child):
                ops.append(cmd(f'/execute in minecraft:{dimension} as {entity} on vehicle run data get entity @s Pos', expect_result=3))
            other = 'overworld' if dimension == 'the_nether' else 'the_nether'
            # A bounded selector pins which level holds each entity: no ghosts
            # left behind and no missing descendants in the destination.
            for entity in (vehicle, rider, child):
                bounded = entity.replace('limit=1', 'limit=1,distance=..10000')
                ops.append(cmd(f'/execute in minecraft:{other} positioned 0 210 0 unless entity {bounded}', expect_result=1))
    ops += setup('/kill @e[type=!player]')
    ops += setup('/summon oak_boat 4.5 210 4.5 {NoGravity:1b,Tags:["tp_tree_vehicle"]}')
    ops.append(cmd(f'/ride @s mount {vehicle}', expect_result=1))
    ops.append(cmd(f'/execute in minecraft:the_nether run tp {vehicle} 6 215 6'))
    ops.append({'op': 'settle'})
    ops.append(cmd('/execute if dimension minecraft:the_nether', expect_result=1))
    ops.append(cmd('/execute on vehicle run data get entity @s Pos', expect_result=3))
    ops.append(cmd('/data get entity @s Pos', expect_result=3))
    ops += setup('/ride @s dismount', '/execute in minecraft:overworld run tp @s 8.5 230 8.5')
    ops.append({'op': 'settle'})
    ops += setup('/execute in minecraft:the_nether run kill @e[tag=tp_tree_vehicle]')
    ops += end_departure_passengers(cmd, setup)
    return ops


def end_departure_passengers(cmd, setup):
    """Leaving the End by its portal block turns the vehicle and every rider
    by the world spawn's yaw and pitch (`Relative.ROTATION`), each rider's
    pitch clamped on its own result (`Entity.calculatePassengerTransition`
    through `PositionMoveRotation.calculateAbsolute`).

    The spawn faces yaw 30, pitch 20: the vehicle at yaw 0, pitch 0 lands at
    30/20, its rider at 10/80 clamps to 40/90 and the nested rider at -5/5
    takes the full turn to 25/25. This exercises the `resolve_arrivals`
    End-departure path (a wrongly zero passenger pitch fails the rider and
    nested reads), which the command-teleport cases above do not reach.
    """
    ops = setup('/kill @e[type=!player]',
                '/execute in minecraft:overworld run setworldspawn 8 215 8 30 20',
                '/execute in minecraft:the_end run tp @s 8.5 230 8.5')
    ops.append({'op': 'settle'})
    ops += setup('/execute in minecraft:the_end run forceload add 0 0',
                 'setblock 2 210 2 minecraft:end_portal',
                 'summon horse 2.5 210 2.5 {NoGravity:1b,Tags:["enddep_vehicle"],'
                 'Passengers:[{id:"minecraft:pig",NoAI:1b,NoGravity:1b,Tags:["enddep_rider"],'
                 'Passengers:[{id:"minecraft:chicken",NoAI:1b,NoGravity:1b,Tags:["enddep_child"]}]}]}',
                 '/rotate @e[tag=enddep_vehicle,limit=1] 0 0',
                 '/rotate @e[tag=enddep_rider,limit=1] 10 80',
                 '/rotate @e[tag=enddep_child,limit=1] -5 5')
    # Baseline: the rotations as summoned and rotated, before any tick can
    # seat the riders or send the tree through the portal.
    for entity in ('enddep_vehicle', 'enddep_rider', 'enddep_child'):
        ops.append(cmd(f'/execute in minecraft:the_end run data get entity @e[tag={entity},limit=1] Rotation',
                       expect_result=2))
    ops.append({'op': 'tick', 'n': 1})
    ops.append(cmd('/execute in minecraft:the_end run data get entity @e[tag=enddep_vehicle,limit=1] Pos',
                   expect_result=3))
    # The teleport tick, then the rotations as the transition left them,
    # before another tick of entity movement can rewrite any of them.
    ops.append({'op': 'tick', 'n': 1})
    for entity in ('enddep_vehicle', 'enddep_rider', 'enddep_child'):
        ops.append(cmd(f'/data get entity @e[tag={entity},limit=1] Rotation', expect_result=2))
    ops.append({'op': 'tick', 'n': 1})
    for entity in ('enddep_vehicle', 'enddep_rider', 'enddep_child'):
        ops.append(cmd(f'/data get entity @e[tag={entity},limit=1] Rotation', expect_result=2))
    ops.append({'op': 'settle'})
    # The arrivals land in the Overworld while the player stayed in the End;
    # from there both sides have loaded the destination level.
    ops += setup('/execute in minecraft:the_end run fill 2 210 2 2 210 2 air',
                 '/execute in minecraft:the_end run forceload remove 0 0',
                 '/execute in minecraft:overworld run tp @s 8.5 230 8.5')
    ops.append({'op': 'settle'})
    ops.append({'op': 'tick', 'n': 2})
    for entity in ('enddep_vehicle', 'enddep_rider', 'enddep_child'):
        for field in ('Pos', 'Rotation'):
            ops.append(cmd(f'/data get entity @e[tag={entity},limit=1] {field}',
                           expect_result=3 if field == 'Pos' else 2))
    ops += setup('/kill @e[type=!player]',
                 '/execute in minecraft:overworld run setworldspawn 8 230 8')
    return ops
