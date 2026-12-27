package kubache.ref01;

import java.nio.file.Files;
import java.nio.file.Path;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Screenshot;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.world.Difficulty;
import net.minecraft.world.level.GameRules;
import net.minecraft.world.level.GameType;
import net.minecraft.world.level.LevelSettings;
import net.minecraft.world.level.WorldDataConfiguration;
import net.minecraft.world.level.levelgen.WorldOptions;
import net.minecraft.world.level.levelgen.presets.WorldPresets;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.neoforged.fml.common.Mod;
import net.neoforged.neoforge.client.event.ClientTickEvent;
import net.neoforged.neoforge.common.NeoForge;

@Mod("ref01")
public final class Fixture {
    private int tick;
    private boolean started;
    private static final BlockPos POS = new BlockPos(0, 181, 0);
    private static final String[] SETUP = {
        "gamerule sendCommandFeedback false", "gamerule doDaylightCycle false",
        "gamerule doWeatherCycle false", "gamerule doMobSpawning false", "time set 6000",
        "weather clear", "fill -6 179 -6 6 179 3 minecraft:smooth_stone",
        "tp @s 0.5 180 -3.5 0 0", "give @s create:shaft 16",
        "setblock 0 181 0 create:shaft[axis=x]"
    };

    public Fixture() {
        NeoForge.EVENT_BUS.addListener(this::onTick);
    }

    private void onTick(ClientTickEvent.Post event) {
        Minecraft mc = Minecraft.getInstance();
        Path dir = mc.gameDirectory.toPath();
        if (!Files.isRegularFile(dir.resolve(".ref01-temporary"))) return;
        try {
            if (!started) {
                if (!(mc.screen instanceof TitleScreen) || mc.getOverlay() != null) return;
                if (Files.exists(dir.resolve("saves/ref01"))) throw new IllegalStateException("World exists");
                started = true;
                var settings = new LevelSettings("ref01", GameType.CREATIVE, false,
                    Difficulty.PEACEFUL, true, new GameRules(), WorldDataConfiguration.DEFAULT);
                mc.createWorldOpenFlows().createFreshLevel("ref01", settings,
                    new WorldOptions(1234L, false, false),
                    access -> access.registryOrThrow(Registries.WORLD_PRESET)
                        .getOrThrow(WorldPresets.FLAT).createWorldDimensions(), mc.screen);
                return;
            }
            if (mc.level == null || mc.player == null || mc.screen != null || mc.getOverlay()!=null) return;
            if (!mc.hasSingleplayerServer() || !mc.isSingleplayer()) return;
            tick++;
            if (Files.isRegularFile(dir.resolve(".slot-filters"))) {
                filters(mc, dir);
                return;
            }
            if (Files.isRegularFile(dir.resolve(".slot-crate"))) {
                crate(mc, dir);
                return;
            }
            if (tick >= 10 && tick < 10 + 3*SETUP.length && (tick - 10) % 3 == 0)
                mc.player.connection.sendCommand(SETUP[(tick-10)/3]);
            if (tick >= 60) {
                mc.player.setYRot(tick < 115 ? 5.000645f : -5.000645f);
                mc.player.setXRot(1.7118214f);
            }
            if (tick == 110 || tick == 165) {
                String label = tick == 110 ? "left" : "right";
                var held = BuiltInRegistries.ITEM.getKey(mc.player.getMainHandItem().getItem());
                var block = BuiltInRegistries.BLOCK.getKey(mc.level.getBlockState(POS).getBlock());
                if (!(mc.hitResult instanceof BlockHitResult hit) || hit.getType()!=HitResult.Type.BLOCK
                        || !hit.getBlockPos().equals(POS) || !held.toString().equals("create:shaft")
                        || !block.toString().equals("create:shaft")
                        || Math.abs(hit.getLocation().x - (tick == 110 ? 0.16653 : 0.83347)) > 0.015)
                    throw new IllegalStateException("Scene mismatch " + held + " " + block + " " + mc.hitResult);
                try (var image = Screenshot.takeScreenshot(mc.getMainRenderTarget())) {
                    image.writeToFile(dir.resolve(label + ".png"));
                }
                var eye = mc.player.getEyePosition();
                var target = hit.getLocation();
                var values = new java.util.LinkedHashMap<String,Object>();
                values.put("block", block.toString());
                values.put("held", held.toString());
                values.put("eye", new double[]{eye.x, eye.y, eye.z});
                values.put("hit", new double[]{target.x, target.y, target.z});
                values.put("flying", mc.player.getAbilities().flying);
                values.put("yaw", mc.player.getYRot());
                values.put("pitch", mc.player.getXRot());
                values.put("fov", mc.options.fov().get());
                Files.writeString(dir.resolve(label + ".json"), new com.google.gson.Gson().toJson(values));
            }
            if (tick == 170) {
                Files.writeString(dir.resolve("passed.txt"), "ref01");
                mc.stop();
            }
        } catch (Exception ex) {
            ex.printStackTrace();
            try { Files.writeString(dir.resolve("failed.txt"), ex.toString()); }
            catch (Exception ignored) {}
            mc.stop();
        }
    }
    private void filters(Minecraft mc, Path dir) throws Exception {
        String[] commands = {
            "gamerule sendCommandFeedback false", "gamerule doDaylightCycle false",
            "gamerule doWeatherCycle false", "gamerule doMobSpawning false", "time set 6000",
            "weather clear", "fill -6 179 -6 6 179 3 minecraft:smooth_stone",
            "setblock 0 180 0 minecraft:smooth_stone", "tp @s 0.5 180 -1.5 0 0",
            "give @s minecraft:iron_ingot 16", "setblock 0 181 1 minecraft:barrel"
        };
        if (tick >= 10 && tick < 10 + 3*commands.length && (tick - 10) % 3 == 0)
            mc.player.connection.sendCommand(commands[(tick-10)/3]);
        if (tick < 60) return;
        int index = (tick-60) / 170, phase = (tick-60) % 170;
        String[] ids = {"brass_funnel[facing=north,extracting=false]", "smart_chute", "basin"};
        String[] names = {"funnel", "chute", "basin"};
        if (index >= ids.length) {
            Files.writeString(dir.resolve("passed.txt"), "filters");
            mc.stop();
            return;
        }
        if (phase == 0) mc.player.connection.sendCommand("setblock 0 181 0 create:" + ids[index]);
        if (phase == 165) mc.player.connection.sendCommand("setblock 0 181 0 air");
        mc.player.getInventory().selected = phase >= 121 ? 1 : 0;
        var eye = mc.player.getEyePosition();
        boolean outside = phase < 34 || (phase >= 92 && phase < 121);
        double dx = (outside ? 0.18 : 0.5) - eye.x;
        double dz = new double[]{0.465625, 0.03125, -0.003125}[index] - eye.z;
        double dy = eye.y - 181 - new double[]{0.7625, 0.6875, 0.75}[index];
        mc.player.setYRot((float)Math.toDegrees(Math.atan2(-dx, dz)));
        mc.player.setXRot((float)Math.toDegrees(Math.atan2(dy, Math.hypot(dx,dz))));
        if (phase == 61 || phase == 132) {
            net.minecraft.client.KeyMapping.click(mc.options.keyUse.getKey());
        }
        String step = switch (phase) {
            case 29 -> "outside";
            case 56 -> "empty";
            case 86 -> "iron";
            case 116 -> "passive";
            case 158 -> "cleared";
            default -> null;
        };
        if (step == null) return;
        String name = names[index] + "-" + step;
        if (!(mc.hitResult instanceof BlockHitResult hit) || !hit.getBlockPos().equals(POS)
                || hit.getDirection() != net.minecraft.core.Direction.NORTH
                || Math.abs(hit.getLocation().x - (outside ? 0.18 : 0.5)) > 0.02)
            throw new IllegalStateException("Missed " + name + " " + mc.hitResult);
        var state = mc.level.getBlockState(POS);
        try (var image = Screenshot.takeScreenshot(mc.getMainRenderTarget())) {
            image.writeToFile(dir.resolve(name + ".png"));
        }
        Files.writeString(dir.resolve(name + ".txt"), state + " " + hit.getLocation()
                + " " + mc.player.getMainHandItem());
    }

    private void crate(Minecraft mc, Path dir) throws Exception {
        String[] commands = {
            "gamerule sendCommandFeedback false", "gamerule doDaylightCycle false",
            "gamerule doWeatherCycle false", "gamerule doMobSpawning false", "time set 6000",
            "weather clear", "fill -6 179 -6 6 179 3 minecraft:smooth_stone",
            "setblock 0 180 -2 minecraft:smooth_stone", "tp @s 0.5 181 -1.5 0 0",
            "give @s minecraft:iron_ingot 16", "setblock 0 180 0 create:creative_crate"
        };
        if (tick >= 10 && tick < 10 + 3*commands.length && (tick - 10) % 3 == 0)
            mc.player.connection.sendCommand(commands[(tick-10)/3]);
        if (tick < 60) return;
        mc.player.setYRot((tick < 90 || (tick >= 155 && tick < 185)) ? 10f : 0f);
        mc.player.setXRot(41.1f);
        if (tick == 115 || tick == 200) {
            var hit = (BlockHitResult) mc.hitResult;
            if (!hit.getBlockPos().equals(new BlockPos(0,180,0)) ||
                    hit.getDirection() != net.minecraft.core.Direction.UP)
                throw new IllegalStateException("Missed crate " + hit);
            mc.gameMode.useItemOn(mc.player, net.minecraft.world.InteractionHand.MAIN_HAND, hit);
        }
        if (tick == 190) mc.player.connection.sendCommand("clear @s");
        String name = switch (tick) {
            case 85 -> "outside";
            case 110 -> "empty";
            case 150 -> "iron";
            case 180 -> "passive";
            case 235 -> "cleared";
            default -> null;
        };
        if (name != null) {
            try (var image = Screenshot.takeScreenshot(mc.getMainRenderTarget())) {
                image.writeToFile(dir.resolve(name + ".png"));
            }
            Files.writeString(dir.resolve(name + ".txt"), mc.hitResult + " " + mc.player.getMainHandItem());
        }
        if (tick == 240) {
            Files.writeString(dir.resolve("passed.txt"), "crate");
            mc.stop();
        }
    }
}
