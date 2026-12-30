import { beforeEach, describe, expect, it, vi } from "vitest";

const writePersisted = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("@/lib/platform", () => ({ inTauri: true }));
vi.mock("@/lib/persist", () => ({ writePersisted }));

import { collectStorage, startStorageMirror } from "./mirrorStorage";

describe("storage mirror", () => {
  beforeEach(() => {
    localStorage.clear();
    writePersisted.mockClear();
  });

  it("collects only Musify's own entries", () => {
    localStorage.setItem("musify.layout", '{"state":{"zoom":1.1},"version":1}');
    localStorage.setItem("musify.lyrics.offset.t1", "300");
    localStorage.setItem("other", "x");
    expect(collectStorage(localStorage)).toEqual({
      "musify.layout": '{"state":{"zoom":1.1},"version":1}',
      "musify.lyrics.offset.t1": "300",
    });
  });

  it("saves shortly after the start and then only what has changed", async () => {
    vi.useFakeTimers();
    localStorage.setItem("musify.lyrics.offset.t1", "300");
    const stop = startStorageMirror();
    await vi.advanceTimersByTimeAsync(5_000);
    expect(writePersisted).toHaveBeenCalledWith("webview.json", "localStorage", {
      "musify.lyrics.offset.t1": "300",
    });
    await vi.advanceTimersByTimeAsync(120_000);
    expect(writePersisted).toHaveBeenCalledTimes(1);
    localStorage.setItem("musify.lyrics.offset.t1", "400");
    await vi.advanceTimersByTimeAsync(60_000);
    expect(writePersisted).toHaveBeenCalledTimes(2);
    stop();
    vi.useRealTimers();
  });
});
