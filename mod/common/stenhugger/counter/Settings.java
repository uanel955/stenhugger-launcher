package stenhugger.counter;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Properties;
import net.fabricmc.loader.api.FabricLoader;

/** De fire valg på indstillingssiden. De gemmes med det samme. */
public enum Settings {
    SHOW("Counter", "On", "Off"),
    FPS("FPS", "On", "Off"),
    CPS("CPS", "Both buttons", "Left only", "Right only", "Off"),
    SIZE("Size", "Normal", "Small");

    private static final Path FILE = FabricLoader.getInstance().getConfigDir().resolve("stenhugger-counter.properties");
    private final String name;
    private final String[] choices;
    private int at;

    Settings(String name, String... choices) { this.name = name; this.choices = choices; }

    static {
        Properties p = new Properties();
        if (Files.exists(FILE)) try (var in = Files.newBufferedReader(FILE)) { p.load(in); } catch (IOException | IllegalArgumentException e) { /* så gælder standarden */ }
        for (Settings s : values()) s.at = Math.max(0, List.of(s.choices).indexOf(p.getProperty(s.name, "")));
    }

    public String label() { return name + ": " + choices[at]; }

    public void next() {
        at = (at + 1) % choices.length;
        StringBuilder out = new StringBuilder();
        for (Settings s : values()) out.append(s.name).append('=').append(s.choices[s.at]).append('\n');
        try { Files.createDirectories(FILE.getParent()); Files.writeString(FILE, out); } catch (IOException e) { /* gælder så kun, til spillet lukkes */ }
    }

    public static float scale() { return SIZE.at == 1 ? 0.5f : 1; }

    /** Linjerne, der skal stå i hjørnet lige nu. */
    public static List<String> lines(int fps) {
        int left = Clicks.LEFT.count(), right = Clicks.RIGHT.count();
        List<String> out = new ArrayList<>();
        if (SHOW.at == 1) return out;
        if (FPS.at == 0) out.add(fps + " FPS");
        if (CPS.at < 3) out.add((CPS.at == 0 ? left + " | " + right : CPS.at == 1 ? left : right) + " CPS");
        return out;
    }
}
