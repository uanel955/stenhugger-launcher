package stenhugger.menu;

import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.StringWidget;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.network.chat.Component;
import stenhugger.counter.Settings;

/** En knap til hvert valg. Et tryk skifter til det næste. */
final class SettingsScreen extends Screen {
    private final Screen parent;

    SettingsScreen(Screen parent) { super(Component.literal("Stenhugger FPS & CPS")); this.parent = parent; }

    @Override protected void init() {
        int x = width / 2 - 100, y = height / 2 - 70, w = font.width(getTitle());
        addRenderableWidget(new StringWidget(width / 2 - w / 2, y, w, 9, getTitle(), font));
        for (Settings s : Settings.values()) {
            y += 24;
            addRenderableWidget(Button.builder(Component.literal(s.label()), b -> { s.next(); b.setMessage(Component.literal(s.label())); }).bounds(x, y, 200, 20).build());
        }
        addRenderableWidget(Button.builder(Component.literal("Done"), b -> onClose()).bounds(x, y + 32, 200, 20).build());
    }

    @Override public void onClose() { Minecraft.getInstance().setScreenAndShow(parent); }
}
