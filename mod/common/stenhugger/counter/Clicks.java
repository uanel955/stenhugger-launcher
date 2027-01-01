package stenhugger.counter;

import java.util.ArrayDeque;

/** Klik inden for det seneste sekund. */
public final class Clicks {
    public static final Clicks LEFT = new Clicks(), RIGHT = new Clicks();
    private final ArrayDeque<Long> times = new ArrayDeque<>();

    public void add() { times.add(System.nanoTime()); }

    public int count() {
        long now = System.nanoTime();
        while (!times.isEmpty() && now - times.peek() > 1_000_000_000L) times.poll();
        return times.size();
    }
}
