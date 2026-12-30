import { fakeTracks } from "@/test/fakeProvider";
import { flushPosition, usePlayer } from "./store";

const disk = vi.hoisted(() => ({ entries: new Map<string, unknown>(), writes: [] as string[] }));
vi.mock("@/lib/persist", () => ({
  readPersisted: async (_file: string, key: string) => disk.entries.get(key),
  writePersisted: async (_file: string, key: string, value: unknown) => {
    disk.writes.push(key);
    disk.entries.set(key, value);
  },
}));

const context = { type: "album" as const, id: "al1", name: "Morning Static" };
const POSITION = "musify.player.position";

describe("saving the player", () => {
  beforeEach(async () => {
    await vi.waitFor(() => expect(usePlayer.persist.hasHydrated()).toBe(true));
    vi.useFakeTimers();
  });
  afterEach(() => vi.useRealTimers());

  it("leaves the queue alone while only the position moves", () => {
    usePlayer.getState().playTracks(fakeTracks.slice(0, 3), 0, context);
    disk.writes.length = 0;
    for (let i = 1; i <= 100; i++) usePlayer.getState().setProgress(i * 100);
    expect(disk.writes).toEqual([]);

    vi.advanceTimersByTime(5_000);
    usePlayer.getState().setProgress(10_100);
    usePlayer.getState().setProgress(10_200);
    expect(disk.writes).toEqual([POSITION]);

    // Pausing writes what is still pending.
    usePlayer.getState().setPlaying(false);
    expect(disk.writes).toEqual([POSITION, POSITION]);
    expect(disk.entries.get(POSITION)).toMatchObject({ positionMs: 10_200 });
  });

  it("writes the position on request and restores it", async () => {
    usePlayer.getState().playTracks(fakeTracks.slice(0, 3), 1, context);
    usePlayer.getState().setProgress(4_200);
    await flushPosition();
    usePlayer.setState({ positionMs: 0 });

    await usePlayer.persist.rehydrate();
    expect(usePlayer.getState().current?.track.id).toBe("t2");
    expect(usePlayer.getState().positionMs).toBe(4_200);
  });
});
