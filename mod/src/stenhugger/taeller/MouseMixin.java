package stenhugger.taeller;

import net.minecraft.client.MouseHandler;
import net.minecraft.client.input.MouseButtonInfo;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import stenhugger.clicks.Clicks;

/** Tæller kun klik i selve spillet, ikke i menuer. */
@Mixin(MouseHandler.class)
abstract class MouseMixin {
    @Shadow public abstract boolean isMouseGrabbed();

    @Inject(method = "onButton", at = @At("HEAD"))
    private void stenhugger$click(long window, MouseButtonInfo button, int action, CallbackInfo ci) {
        if (action != 1 || !isMouseGrabbed()) return;
        if (button.input() == 0) Clicks.LEFT.add();
        if (button.input() == 1) Clicks.RIGHT.add();
    }
}
