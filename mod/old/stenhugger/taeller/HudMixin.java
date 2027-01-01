package stenhugger.taeller;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.Arrays;
import net.minecraft.class_310;
import net.minecraft.class_327;
import net.minecraft.class_332;
import net.minecraft.class_9779;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import stenhugger.clicks.Clicks;

/** Som i 26.x, men med de navne, Fabric bruger i 1.21. */
@Mixin(targets = "net.minecraft.class_329")
abstract class HudMixin {
    private static MethodHandle stenhugger$text;

    @Inject(method = "method_1765(Lnet/minecraft/class_332;Lnet/minecraft/class_9779;)V", at = @At("HEAD"), remap = false)
    private void stenhugger$counters(class_332 g, class_9779 t, CallbackInfo ci) throws Throwable {
        class_310 mc = class_310.method_1551();
        int left = Clicks.LEFT.count(), right = Clicks.RIGHT.count();
        if (mc.method_53526().method_53536()) return;
        // Metoden gav et tal tilbage før 1.21.6 og gør det ikke siden.
        if (stenhugger$text == null) stenhugger$text = MethodHandles.publicLookup().unreflect(Arrays.stream(class_332.class.getMethods())
            .filter(m -> m.getName().equals("method_51433")).findFirst().orElseThrow())
            .asType(MethodType.methodType(void.class, class_332.class, class_327.class, String.class, int.class, int.class, int.class, boolean.class));
        stenhugger$text.invokeExact(g, mc.field_1772, mc.method_47599() + " FPS", 4, 4, 0xFFFFFFFF, true);
        stenhugger$text.invokeExact(g, mc.field_1772, left + " | " + right + " CPS", 4, 15, 0xFFFFFFFF, true);
    }
}
