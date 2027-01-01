package stenhugger.menu;

import net.minecraft.class_2561;
import net.minecraft.class_310;
import net.minecraft.class_4185;
import net.minecraft.class_437;
import net.minecraft.class_7842;
import stenhugger.counter.Settings;

/** En knap til hvert valg. Et tryk skifter til det næste. */
final class SettingsScreen extends class_437 {
    private static final String TITLE = "Stenhugger FPS & CPS";
    private final class_437 parent;

    SettingsScreen(class_437 parent) { super(class_2561.method_43470(TITLE)); this.parent = parent; }

    @Override protected void method_25426() {
        int x = field_22789 / 2 - 100, y = field_22790 / 2 - 70, w = field_22793.method_1727(TITLE);
        method_37063(new class_7842(field_22789 / 2 - w / 2, y, w, 9, class_2561.method_43470(TITLE), field_22793));
        for (Settings s : Settings.values()) {
            y += 24;
            method_37063(class_4185.method_46430(class_2561.method_43470(s.label()), b -> { s.next(); b.method_25355(class_2561.method_43470(s.label())); }).method_46434(x, y, 200, 20).method_46431());
        }
        method_37063(class_4185.method_46430(class_2561.method_43470("Done"), b -> method_25419()).method_46434(x, y + 32, 200, 20).method_46431());
    }

    @Override public void method_25419() { class_310.method_1551().method_1507(parent); }
}
