package stenhugger.taeller;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.Arrays;
import net.minecraft.class_310;
import net.minecraft.class_327;
import net.minecraft.class_332;
import net.minecraft.class_4587;
import net.minecraft.class_9779;
import org.joml.Matrix3x2fStack;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import stenhugger.counter.Settings;

/** Som i 26.x, men med de navne, Fabric bruger i 1.21. */
@Mixin(targets = "net.minecraft.class_329")
abstract class HudMixin {
    private static MethodHandle stenhugger$text;

    @Inject(method = "method_1765(Lnet/minecraft/class_332;Lnet/minecraft/class_9779;)V", at = @At("HEAD"), remap = false)
    private void stenhugger$counters(class_332 g, class_9779 t, CallbackInfo ci) throws Throwable {
        class_310 mc = class_310.method_1551();
        var lines = Settings.lines(mc.method_47599());
        if (lines.isEmpty() || mc.method_53526().method_53536()) return;
        // Metoden gav et tal tilbage før 1.21.6 og gør det ikke siden.
        if (stenhugger$text == null) stenhugger$text = stenhugger$find(class_332.class, "method_51433")
            .asType(MethodType.methodType(void.class, class_332.class, class_327.class, String.class, int.class, int.class, int.class, boolean.class));
        float scale = Settings.scale();
        Object pose = stenhugger$find(class_332.class, "method_51448").invoke(g);
        if (pose instanceof Matrix3x2fStack m) { m.pushMatrix(); m.translate(4, 4); m.scale(scale); }
        else { class_4587 m = (class_4587) pose; m.method_22903(); m.method_46416(4, 4, 0); m.method_22905(scale, scale, 1); }
        for (int i = 0; i < lines.size(); i++) stenhugger$text.invokeExact(g, mc.field_1772, lines.get(i), 0, i * 11, 0xFFFFFFFF, true);
        if (pose instanceof Matrix3x2fStack m) m.popMatrix(); else ((class_4587) pose).method_22909();
    }

    private static MethodHandle stenhugger$find(Class<?> c, String name) throws IllegalAccessException {
        return MethodHandles.publicLookup().unreflect(Arrays.stream(c.getMethods()).filter(m -> m.getName().equals(name)).findFirst().orElseThrow());
    }
}
