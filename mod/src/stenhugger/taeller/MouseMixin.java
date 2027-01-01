package stenhugger.taeller;

import com.mojang.blaze3d.platform.InputConstants;
import net.minecraft.client.MouseHandler;
import net.minecraft.client.input.MouseButtonInfo;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import stenhugger.counter.Clicks;

/** Tæller kun klik i selve spillet, ikke i menuer. */
@Mixin(MouseHandler.class)
abstract class MouseMixin {
    @Shadow public abstract boolean isMouseGrabbed();

    // Tallene skiftede i Minecraft 26.3, så de læses fra spillet selv. Skrev vi navnene direkte, ville tallene blive bygget fast ind her.
    private static final int LEFT = stenhugger$code("MOUSE_BUTTON_LEFT"), RIGHT = stenhugger$code("MOUSE_BUTTON_RIGHT");

    private static int stenhugger$code(String name) {
        try { return InputConstants.class.getField(name).getInt(null); } catch (ReflectiveOperationException e) { return -1; }
    }

    @Inject(method = "onButton", at = @At("HEAD"))
    private void stenhugger$click(long window, MouseButtonInfo button, int action, CallbackInfo ci) {
        if (action != 1 || !isMouseGrabbed()) return;
        if (button.input() == LEFT) Clicks.LEFT.add();
        if (button.input() == RIGHT) Clicks.RIGHT.add();
    }
}
