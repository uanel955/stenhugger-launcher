package stenhugger.menu;

import com.terraformersmc.modmenu.api.ConfigScreenFactory;
import com.terraformersmc.modmenu.api.ModMenuApi;

/** Giver modden en indstillingsknap i Mod Menu. Uden Mod Menu bliver klassen aldrig brugt. */
public final class MenuEntry implements ModMenuApi {
    @Override public ConfigScreenFactory<?> getModConfigScreenFactory() { return SettingsScreen::new; }
}
