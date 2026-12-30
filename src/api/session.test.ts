import { OfflineProvider } from "@/features/downloads/offlineProvider";
import { useDownloads } from "@/features/downloads/store";
import { usePlayer } from "@/player/store";
import { createFakeProvider, fakeServer, fakeTracks } from "@/test/fakeProvider";
import { httpStatusError } from "./http";
import { ProviderError, type MusicProvider, type ServerConfig } from "./provider";
import { factoryFor } from "./registry";
import { saveSecret } from "./secrets";
import { useSession } from "./session";

const engine = vi.hoisted(() => ({ send: vi.fn() }));
vi.mock("@/player/engine", () => ({ audioEngine: () => engine }));
vi.mock("./registry", () => ({ factoryFor: vi.fn() }));
vi.mock("./secrets", () => ({
  loadSecret: vi.fn(async () => "secret"),
  saveSecret: vi.fn(async () => {}),
  deleteSecret: vi.fn(async () => {}),
}));
vi.mock("@/lib/persist", () => ({
  readPersisted: vi.fn(async (_file: string, key: string) => (key === "servers" ? [fakeServer] : null)),
  writePersisted: vi.fn(async () => {}),
}));
vi.mock("@/features/downloads/api", async () => (await import("@/test/downloadsApiMock")).downloadsApiMock());

const networkError = () => new ProviderError("network", "unreachable");

/** Makes `factoryFor(...).connect` follow the given outcomes in order (the last one repeats). */
function connectOutcomes(...outcomes: (MusicProvider | ProviderError)[]) {
  const connect = vi.fn(async () => {
    const next = outcomes.length > 1 ? outcomes.shift()! : outcomes[0]!;
    if (next instanceof ProviderError) throw next;
    return next;
  });
  vi.mocked(factoryFor).mockReturnValue({ connect } as never);
  return connect;
}

beforeEach(() => {
  vi.useFakeTimers();
  useDownloads.getState().reset();
  useSession.setState({
    servers: [],
    activeServerId: undefined,
    provider: null,
    status: "loading",
    error: undefined,
    offline: false,
    reconnecting: false,
  });
});

afterEach(async () => {
  // Stop any reconnect timer the session left behind.
  vi.mocked(factoryFor).mockReturnValue({ connect: async () => createFakeProvider() } as never);
  await useSession.getState().reconnect();
  vi.useRealTimers();
});

describe("session connection", () => {
  it("connects normally when the server answers", async () => {
    connectOutcomes(createFakeProvider());
    await useSession.getState().init();
    const state = useSession.getState();
    expect(state).toMatchObject({ status: "ready", offline: false });
    expect(state.provider?.server.id).toBe("srv1");
    expect(state.provider).not.toBeInstanceOf(OfflineProvider);
  });

  it("starts in offline mode when the server can't be reached", async () => {
    connectOutcomes(networkError());
    await useSession.getState().init();
    const state = useSession.getState();
    expect(state).toMatchObject({ status: "ready", offline: true, reconnecting: false });
    expect(state.provider).toBeInstanceOf(OfflineProvider);
    expect(useDownloads.getState().serverId).toBe("srv1");
    await expect(state.provider!.ping()).rejects.toMatchObject({ kind: "network" });
  });

  it("treats timeouts like an unreachable server", async () => {
    connectOutcomes(new ProviderError("timeout", "slow"));
    await useSession.getState().init();
    expect(useSession.getState().offline).toBe(true);
  });

  it.each([502, 503])("starts in offline mode behind a proxy answering %i", async (status) => {
    connectOutcomes(httpStatusError(status, "https://music.test/rest/ping"));
    await useSession.getState().init();
    expect(useSession.getState()).toMatchObject({ status: "ready", offline: true });
  });

  it("stays offline and retries until the server refuses the credentials", async () => {
    const connect = connectOutcomes(
      networkError(),
      httpStatusError(503, "https://music.test/rest/ping"),
      new ProviderError("invalidResponse", "captive portal"),
      createFakeProvider(),
    );
    await useSession.getState().init();
    await useSession.getState().retryNow();
    expect(useSession.getState()).toMatchObject({ offline: true, reconnecting: false });
    await useSession.getState().retryNow();
    expect(useSession.getState()).toMatchObject({ status: "ready", offline: true, reconnecting: false });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(connect).toHaveBeenCalledTimes(4);
    expect(useSession.getState().offline).toBe(false);
  });

  it("does not go offline for a refused login", async () => {
    connectOutcomes(new ProviderError("auth", "nope"));
    await useSession.getState().init();
    expect(useSession.getState()).toMatchObject({ status: "error", offline: false, provider: null });
  });

  it("reconnects by itself with growing pauses and leaves offline mode", async () => {
    const online = createFakeProvider();
    const connect = connectOutcomes(networkError(), networkError(), networkError(), online);
    await useSession.getState().init();
    expect(useSession.getState().offline).toBe(true);

    await vi.advanceTimersByTimeAsync(4_900);
    expect(connect).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(200); // 5 s: first retry fails
    expect(connect).toHaveBeenCalledTimes(2);
    expect(useSession.getState().offline).toBe(true);
    await vi.advanceTimersByTimeAsync(9_000);
    expect(connect).toHaveBeenCalledTimes(2); // next one only after 10 s
    await vi.advanceTimersByTimeAsync(1_500);
    expect(connect).toHaveBeenCalledTimes(3);
    await vi.advanceTimersByTimeAsync(20_500); // 20 s later it works
    expect(connect).toHaveBeenCalledTimes(4);

    const state = useSession.getState();
    expect(state.offline).toBe(false);
    expect(state.provider).not.toBeInstanceOf(OfflineProvider);
    expect(state.provider?.server.id).toBe("srv1");
    // No further attempts once connected.
    await vi.advanceTimersByTimeAsync(120_000);
    expect(connect).toHaveBeenCalledTimes(4);
  });

  it("reconnects right away on request", async () => {
    connectOutcomes(networkError(), createFakeProvider());
    await useSession.getState().init();
    await useSession.getState().retryNow();
    expect(useSession.getState()).toMatchObject({ offline: false, reconnecting: false });
  });

  it("falls back to the login when the server rejects the stored credentials while offline", async () => {
    connectOutcomes(networkError(), new ProviderError("auth", "changed password"));
    await useSession.getState().init();
    await useSession.getState().retryNow();
    expect(useSession.getState()).toMatchObject({ status: "error", offline: false, provider: null });
    expect(useSession.getState().error?.kind).toBe("auth");
  });
});

describe("saved servers", () => {
  const login = (changes: Partial<ServerConfig>) => ({
    server: { ...fakeServer, id: "fresh", addedAt: "2027-01-01T00:00:00Z", ...changes },
    secret: "new-secret",
  });
  const ids = () => useSession.getState().servers.map((s) => s.id);

  beforeEach(() => {
    usePlayer.getState().resetQueue();
    engine.send.mockClear();
  });

  async function signedInAndPlaying() {
    connectOutcomes(createFakeProvider());
    await useSession.getState().init();
    usePlayer.getState().playTracks(fakeTracks, 0, { type: "queue", name: "Queue" });
  }

  it("keeps the id, and with it the local data, when signing in again", async () => {
    await signedInAndPlaying();
    await useSession.getState().addServer(login({ username: "Tester", url: "http://TEST.local/" }));
    expect(ids()).toEqual(["srv1"]);
    expect(useSession.getState().servers[0]!.addedAt).toBe(fakeServer.addedAt);
    expect(saveSecret).toHaveBeenLastCalledWith("srv1", "new-secret");
    expect(usePlayer.getState().current).not.toBeNull();
  });

  it("empties the queue and stops the engine for another account or server", async () => {
    await signedInAndPlaying();
    await useSession.getState().addServer(login({ username: "someone-else" }));
    expect(ids()).toEqual(["srv1", "fresh"]);
    expect(usePlayer.getState()).toMatchObject({ current: null, contextItems: [], manualQueue: [] });
    expect(engine.send).toHaveBeenCalledWith({ type: "stop" });
  });

  it("never shows the pages without a server while signing out", async () => {
    connectOutcomes(createFakeProvider());
    await useSession.getState().init();
    const broken = vi.fn();
    const off = useSession.subscribe((s) => s.status === "ready" && !s.provider && broken());
    await useSession.getState().removeServer("srv1");
    off();
    expect(broken).not.toHaveBeenCalled();
    expect(useSession.getState().status).toBe("signedOut");
  });

  it("matches an API key only to the entry whose key was refused", async () => {
    const keyed = { username: "", authMode: "apiKey" as const };
    connectOutcomes(createFakeProvider());
    await useSession.getState().addServer(login({ ...keyed, id: "key1" }));
    await useSession.getState().addServer(login({ ...keyed, id: "key2" }));
    expect(ids()).toEqual(["key1", "key2"]);

    useSession.setState({ status: "error", error: new ProviderError("auth", "revoked") });
    await useSession.getState().addServer(login({ ...keyed, id: "key3" }));
    expect(ids()).toEqual(["key1", "key2"]);
  });
});

describe("connection loss while the app is running", () => {
  async function connected() {
    const raw = createFakeProvider();
    connectOutcomes(raw, networkError());
    await useSession.getState().init();
    return raw;
  }

  it("switches to offline mode when a request fails and the server doesn't answer a ping", async () => {
    const raw = await connected();
    vi.spyOn(raw, "getAlbum").mockRejectedValue(networkError());
    vi.spyOn(raw, "ping").mockRejectedValue(networkError());
    await expect(useSession.getState().provider!.getAlbum("al1")).rejects.toMatchObject({ kind: "network" });
    await vi.waitFor(() => expect(useSession.getState().offline).toBe(true));
    expect(useSession.getState().provider).toBeInstanceOf(OfflineProvider);
  });

  it("stays online when only one request failed", async () => {
    const raw = await connected();
    vi.spyOn(raw, "getAlbum").mockRejectedValue(networkError());
    const ping = vi.spyOn(raw, "ping").mockResolvedValue();
    await expect(useSession.getState().provider!.getAlbum("al1")).rejects.toMatchObject({ kind: "network" });
    await vi.waitFor(() => expect(ping).toHaveBeenCalled());
    expect(useSession.getState().offline).toBe(false);
  });

  it("does not ping after errors that are not about the connection", async () => {
    const raw = await connected();
    vi.spyOn(raw, "getAlbum").mockRejectedValue(new ProviderError("notFound", "gone"));
    const ping = vi.spyOn(raw, "ping");
    await expect(useSession.getState().provider!.getAlbum("al1")).rejects.toMatchObject({ kind: "notFound" });
    expect(ping).not.toHaveBeenCalled();
  });

  it("goes offline when the engine reports a network error for a stream", async () => {
    const raw = await connected();
    vi.spyOn(raw, "ping").mockRejectedValue(new ProviderError("timeout", "slow"));
    await useSession.getState().checkConnection();
    expect(useSession.getState().offline).toBe(true);
  });
});
