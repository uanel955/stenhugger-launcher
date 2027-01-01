package stenhugger.taeller;

import net.minecraft.class_11910;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Coerce;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import stenhugger.counter.Clicks;

/** Tæller kun klik i selve spillet, ikke i menuer. */
@Mixin(targets = "net.minecraft.class_312")
abstract class MouseMixin {
    @Shadow(remap = false) public abstract boolean method_1613();

    // Object, fordi class_11910 ikke findes før 1.21.9.
    @Inject(method = "method_1601(JLnet/minecraft/class_11910;I)V", at = @At("HEAD"), remap = false)
    private void stenhugger$click(long window, @Coerce Object button, int action, CallbackInfo ci) { stenhugger$add(((class_11910) button).comp_4801(), action); }

    @Inject(method = "method_1601(JIII)V", at = @At("HEAD"), remap = false) // før 1.21.9
    private void stenhugger$clickOld(long window, int button, int action, int mods, CallbackInfo ci) { stenhugger$add(button, action); }

    private void stenhugger$add(int button, int action) {
        if (action != 1 || !method_1613()) return;
        if (button == 0) Clicks.LEFT.add();
        if (button == 1) Clicks.RIGHT.add();
    }
}
