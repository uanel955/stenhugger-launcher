package stenhugger.taeller;

import net.minecraft.client.DeltaTracker;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import stenhugger.counter.Settings;

/** Tegner tallene sammen med resten af skærmen, så F1 også skjuler dem. */
@Mixin(targets = {"net.minecraft.client.gui.Hud", "net.minecraft.client.gui.Gui"}) // Gui før 26.2, Hud siden
abstract class HudMixin {
    private static final String EFFECTS = "extractEffects(Lnet/minecraft/client/gui/GuiGraphicsExtractor;";

    @Inject(method = EFFECTS + ")V", at = @At("HEAD"))
    private void stenhugger$counters(GuiGraphicsExtractor g, CallbackInfo ci) { stenhugger$draw(g); }

    @Inject(method = EFFECTS + "Lnet/minecraft/client/DeltaTracker;)V", at = @At("HEAD")) // før 26.4
    private void stenhugger$countersOld(GuiGraphicsExtractor g, DeltaTracker t, CallbackInfo ci) { stenhugger$draw(g); }

    private static void stenhugger$draw(GuiGraphicsExtractor g) {
        Minecraft mc = Minecraft.getInstance();
        var lines = Settings.lines(mc.getFps());
        if (lines.isEmpty() || mc.getDebugOverlay().showDebugScreen()) return;
        float scale = Settings.scale();
        g.pose().pushMatrix();
        g.pose().translate(4, 4).scale(scale);
        for (int i = 0; i < lines.size(); i++) g.text(mc.font, lines.get(i), 0, i * 11, 0xFFFFFFFF);
        g.pose().popMatrix();
    }
}
