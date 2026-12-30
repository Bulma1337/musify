import { create } from "zustand";
import { persist, type PersistStorage, type StorageValue } from "zustand/middleware";
import type { Track } from "@/api/provider";
import { moveItems } from "@/lib/dnd";
import { readPersisted, writePersisted } from "@/lib/persist";
import { useSettings } from "@/settings/store";
import { interleave, shuffleOrder } from "./shuffle";

/** Where the current queue came from (shown as "Als Nächstes aus: …", used for "now playing" highlights). */
export interface PlayContext {
  type: "album" | "playlist" | "artist" | "liked" | "search" | "genre" | "queue" | "mix";
  id?: string;
  name: string;
}

export type RepeatMode = "off" | "all" | "one";
/** "smart" = Shuffle+ (shuffle with recommendations mixed in). */
export type ShuffleMode = "off" | "shuffle" | "smart";

interface QueueItem {
  /** Unique per queue entry (the same track may appear twice). */
  key: string;
  track: Track;
  /** Added via "Zur Warteschlange hinzufügen" (plays before the context continues). */
  manual: boolean;
  /** Added by Shuffle+ or autoplay, not part of the original context. */
  recommended?: boolean;
  /** Removed from the upcoming list by the user: stays out when the order is rebuilt. */
  removed?: boolean;
}

interface PlayerState {
  /** Tracks from the play context in context order (recommendations appended at the end). */
  context: PlayContext | null;
  contextItems: QueueItem[];
  /** Playback order over `contextItems` indices (identity order unless shuffled). */
  order: number[];
  /** Position in `order` of the current context track. */
  orderIndex: number;
  /** Manually queued items, played before the context continues. */
  manualQueue: QueueItem[];
  /** The playing item (from the context or the manual queue). */
  current: QueueItem | null;
  history: QueueItem[];

  isPlaying: boolean;
  positionMs: number;
  durationMs: number;
  buffering: boolean;
  volume: number;
  muted: boolean;
  /** This computer's volume while a network speaker uses `volume` and `muted`. */
  localVolume: { volume: number; muted: boolean } | null;
  shuffle: ShuffleMode;
  repeat: RepeatMode;

  /** Incremented when the user starts `current` from `positionMs` (play, next, previous, jump). */
  startNonce: number;
  /** Incremented when the user seeks within `current`. */
  seekNonce: number;

  playTracks(tracks: Track[], startIndex: number, context: PlayContext): void;
  /**
   * Replaces the queue with `tracks` (in order, no shuffle) at `index` and `positionMs`, e.g. a queue
   * saved on the server by another device. Starts playing only with `play`.
   */
  restoreQueue(input: {
    tracks: Track[];
    index: number;
    positionMs: number;
    context: PlayContext;
    play: boolean;
  }): void;
  togglePlay(): void;
  setPlaying(playing: boolean): void;
  /** User skips forward (always advances, also with repeat-one). */
  next(): void;
  previous(): void;
  seek(positionMs: number): void;
  setVolume(volume: number): void;
  toggleMute(): void;
  /** A network speaker takes over the volume control: set this computer's volume aside. */
  holdLocalVolume(): void;
  /** Back on this computer: its own volume again. */
  restoreLocalVolume(): void;
  cycleRepeat(): void;
  /** `recommendations` are mixed in for Shuffle+ ("smart"). */
  setShuffle(mode: ShuffleMode, recommendations?: Track[]): void;
  addToQueue(tracks: Track[]): void;
  playNext(tracks: Track[]): void;
  /** Reorders the manually queued items (indices within `manualQueue`). */
  moveManual(from: number[], to: number): void;
  /** Reorders the upcoming context items (indices within `upcomingContextItems`). */
  moveUpcoming(from: number[], to: number): void;
  removeFromQueue(keys: string[]): void;
  clearManualQueue(): void;
  /** Stops playback and empties the whole queue (e.g. when switching to another server). */
  resetQueue(): void;
  /** Plays a queued item now, skipping everything before it. */
  jumpTo(key: string): void;
  /** Appends autoplay recommendations after the context. */
  appendRecommendations(tracks: Track[]): void;
  /** The engine moved on to the queue item `key` by itself (gapless / crossfade / repeat-one). */
  advanceTo(key: string): void;
  /** The item `key` after the current one can't be played: step over it without playing it. */
  skipUpcoming(key: string): void;
  /** The engine reached the end and nothing follows. */
  finished(): void;
  /** Engine/progress updates. */
  setProgress(positionMs: number, durationMs?: number): void;
  setBuffering(buffering: boolean): void;
}

let keyCounter = 0;
const makeItem = (track: Track, manual = false, recommended = false): QueueItem => ({
  key: `q${Date.now().toString(36)}${++keyCounter}`,
  track,
  manual,
  ...(recommended ? { recommended: true } : {}),
});

const pushHistory = (s: PlayerState) => (s.current ? [s.current, ...s.history].slice(0, 100) : s.history);

function playOrder(items: QueueItem[], first: number, mode: ShuffleMode): number[] {
  if (mode === "off") return items.map((_, i) => i);
  const algorithm = useSettings.getState().shuffleAlgorithm;
  return shuffleOrder(
    items.map((i) => i.track),
    first,
    algorithm,
  );
}

/**
 * Where the queue goes after the current item, ignoring repeat-one (that repeats the item, see
 * `peekNext`). At the end the context starts over with repeat-all; a skip by the user (`userSkip`)
 * also starts over with repeat-one, since repeat is on either way.
 */
function following(
  s: PlayerState,
  userSkip = false,
): { item: QueueItem; manual: boolean; orderIndex: number } | null {
  const manual = s.manualQueue[0];
  if (manual) return { item: manual, manual: true, orderIndex: s.orderIndex };
  let orderIndex = s.orderIndex + 1;
  if (orderIndex >= s.order.length) {
    const loops = s.repeat === "all" || (userSkip && s.repeat === "one");
    if (!loops || s.order.length === 0) return null;
    orderIndex = 0;
  }
  const item = s.contextItems[s.order[orderIndex] ?? -1];
  return item ? { item, manual: false, orderIndex } : null;
}

type PersistedPlayer = Pick<
  PlayerState,
  | "context"
  | "contextItems"
  | "order"
  | "orderIndex"
  | "manualQueue"
  | "current"
  | "positionMs"
  | "durationMs"
  | "volume"
  | "muted"
  | "shuffle"
  | "repeat"
>;

/** The position has an entry of its own: it changes many times a second, the queue does not. */
interface SavedPosition {
  /** Queue key it belongs to. */
  key: string | null;
  positionMs: number;
  durationMs: number;
}

const FILE = "player.json";
const NAME = "musify.player";
const positionName = (name: string) => `${name}.position`;
/** While playing, the position is written at most this often. */
const POSITION_EVERY_MS = 5_000;

/** What the two entries were last written with. */
let writtenQueue: PersistedPlayer | null = null;
let writtenPosition = { positionMs: 0, durationMs: 0, at: 0 };

function writePosition(
  name: string,
  s: Pick<PlayerState, "current" | "positionMs" | "durationMs">,
): Promise<void> {
  writtenPosition = { positionMs: s.positionMs, durationMs: s.durationMs, at: Date.now() };
  const position: SavedPosition = {
    key: s.current?.key ?? null,
    positionMs: s.positionMs,
    durationMs: s.durationMs,
  };
  return writePersisted(FILE, positionName(name), position);
}

/** Queue state survives restarts (plugin-store file in the app, localStorage in the preview). */
const storage: PersistStorage<PersistedPlayer> = {
  async getItem(name) {
    // Both reads start before anything can be written.
    const [raw, position] = await Promise.all([
      readPersisted<string>(FILE, name),
      readPersisted<SavedPosition>(FILE, positionName(name)),
    ]);
    if (!raw) return null;
    const saved = JSON.parse(raw) as StorageValue<PersistedPlayer>;
    if (position && position.key === saved.state.current?.key) {
      saved.state.positionMs = position.positionMs;
      saved.state.durationMs = position.durationMs;
    }
    return saved;
  },
  // Called after every change of the store, so it has to sort out what needs writing at all.
  setItem(name, value) {
    const state = value.state;
    const queue = writtenQueue;
    const queueChanged =
      !queue ||
      (Object.keys(state) as (keyof PersistedPlayer)[]).some(
        (k) => k !== "positionMs" && k !== "durationMs" && state[k] !== queue[k],
      );
    if (queueChanged) {
      writtenQueue = state;
      return Promise.all([writePersisted(FILE, name, JSON.stringify(value)), writePosition(name, state)]);
    }
    const moved =
      state.positionMs !== writtenPosition.positionMs || state.durationMs !== writtenPosition.durationMs;
    // Not playing (pause, seek while paused): nothing else may follow, so it is written right away.
    const due = !usePlayer.getState().isPlaying || Date.now() - writtenPosition.at >= POSITION_EVERY_MS;
    return moved && due ? writePosition(name, state) : undefined;
  },
  removeItem(name) {
    writtenQueue = null;
    return Promise.all([writePersisted(FILE, name, null), writePersisted(FILE, positionName(name), null)]);
  },
};

/** Writes the position now, however recently it was written (before the app closes). */
export function flushPosition(): Promise<void> {
  const s = usePlayer.getState();
  // Nothing loaded (or not restored yet): leave the saved position alone.
  return s.current ? writePosition(NAME, s) : Promise.resolve();
}

/**
 * Queue and transport state. The UI changes it; `src/player/bridge.ts` forwards user intent
 * (`startNonce`, `seekNonce`, play/pause, volume) to the audio engine and applies engine events back.
 */
export const usePlayer = create<PlayerState>()(
  persist(
    (set, get) => ({
      context: null,
      contextItems: [],
      order: [],
      orderIndex: 0,
      manualQueue: [],
      current: null,
      history: [],
      isPlaying: false,
      positionMs: 0,
      durationMs: 0,
      buffering: false,
      volume: 0.8,
      muted: false,
      localVolume: null,
      shuffle: "off",
      repeat: "off",
      startNonce: 0,
      seekNonce: 0,

      playTracks(tracks, startIndex, context) {
        if (tracks.length === 0) return;
        const items = tracks.map((t) => makeItem(t));
        const start = Math.min(Math.max(startIndex, 0), items.length - 1);
        // Shuffle+ recommendations belong to one context; a new context starts as plain shuffle.
        const shuffle = get().shuffle === "smart" ? "shuffle" : get().shuffle;
        const order = playOrder(items, start, shuffle);
        set({
          context,
          contextItems: items,
          order,
          orderIndex: order.indexOf(start),
          current: items[start] ?? null,
          history: pushHistory(get()),
          isPlaying: true,
          positionMs: 0,
          durationMs: items[start]?.track.durationMs ?? 0,
          shuffle,
          startNonce: get().startNonce + 1,
        });
      },

      restoreQueue({ tracks, index, positionMs, context, play }) {
        if (tracks.length === 0) return;
        const items = tracks.map((t) => makeItem(t));
        const start = Math.min(Math.max(index, 0), items.length - 1);
        const current = items[start] ?? null;
        const durationMs = current?.track.durationMs ?? 0;
        set({
          context,
          contextItems: items,
          order: items.map((_, i) => i),
          orderIndex: start,
          manualQueue: [],
          current,
          history: pushHistory(get()),
          isPlaying: play,
          positionMs: Math.min(Math.max(positionMs, 0), durationMs > 0 ? durationMs : positionMs),
          durationMs,
          shuffle: "off",
          // Playing right away goes through a fresh start at the restored position.
          ...(play ? { startNonce: get().startNonce + 1 } : {}),
        });
      },

      togglePlay: () => set({ isPlaying: get().current ? !get().isPlaying : false }),
      setPlaying: (playing) => set({ isPlaying: playing }),

      next() {
        const s = get();
        const step = following(s, true);
        if (!step) {
          set({ isPlaying: false, positionMs: 0, seekNonce: s.seekNonce + 1 });
          return;
        }
        set({
          current: step.item,
          manualQueue: step.manual ? s.manualQueue.slice(1) : s.manualQueue,
          orderIndex: step.orderIndex,
          history: pushHistory(s),
          positionMs: 0,
          durationMs: step.item.track.durationMs,
          startNonce: s.startNonce + 1,
        });
      },

      previous() {
        const s = get();
        // Restart the current track unless we are within its first 3 seconds (common player behaviour).
        // At the first track, repeat (all or one) goes on with the last one; without repeat it restarts.
        const atStart = s.orderIndex === 0;
        const wraps = atStart && s.repeat !== "off" && s.order.length > 1;
        if (s.positionMs > 3000 || s.current?.manual || (atStart && !wraps)) {
          set({ positionMs: 0, seekNonce: s.seekNonce + 1 });
          return;
        }
        const orderIndex = atStart ? s.order.length - 1 : s.orderIndex - 1;
        const item = s.contextItems[s.order[orderIndex] ?? 0] ?? null;
        set({
          orderIndex,
          current: item,
          positionMs: 0,
          durationMs: item?.track.durationMs ?? 0,
          startNonce: s.startNonce + 1,
        });
      },

      seek: (positionMs) =>
        set({
          positionMs: Math.max(0, Math.min(positionMs, get().durationMs)),
          seekNonce: get().seekNonce + 1,
        }),
      setVolume: (volume) => set({ volume: Math.max(0, Math.min(1, volume)), muted: false }),
      toggleMute: () => set({ muted: !get().muted }),
      // Kept when already set aside: `volume` is the speaker's then.
      holdLocalVolume: () =>
        set({ localVolume: get().localVolume ?? { volume: get().volume, muted: get().muted } }),
      restoreLocalVolume() {
        const saved = get().localVolume;
        if (saved) set({ ...saved, localVolume: null });
      },
      cycleRepeat: () =>
        set({ repeat: get().repeat === "off" ? "all" : get().repeat === "all" ? "one" : "off" }),

      setShuffle(mode, recommendations = []) {
        const s = get();
        // Where the context stands: at the current track, or, while a queued one plays, the last before it.
        const cursorKey =
          s.current && !s.current.manual ? s.current.key : s.contextItems[s.order[s.orderIndex] ?? -1]?.key;
        // Drop earlier recommendations (they are always at the end of contextItems), but not the one the
        // queue stands at. Removed entries stay listed, outside the order.
        const items = s.contextItems.filter((i) => !i.recommended || i.key === cursorKey);
        const live = items.flatMap((item, i) => (item.removed ? [] : [i]));
        if (live.length === 0) {
          set({ shuffle: mode });
          return;
        }
        const currentIndex = Math.max(
          0,
          items.findIndex((i) => i.key === cursorKey),
        );
        let contextItems = items;
        let order = playOrder(
          live.map((i) => items[i]!),
          Math.max(0, live.indexOf(currentIndex)),
          mode === "off" ? "off" : "shuffle",
        ).map((i) => live[i]!);
        if (mode === "off" && items[currentIndex]?.recommended) {
          // A recommendation has no place in the context: go on after the last context track heard.
          const heard = s.order
            .slice(0, s.orderIndex)
            .map((i) => s.contextItems[i]!)
            .findLast((i) => !i.recommended);
          order = order.filter((i) => i !== currentIndex);
          order.splice(order.findIndex((i) => items[i] === heard) + 1, 0, currentIndex);
        }
        if (mode === "smart" && recommendations.length > 0) {
          const known = new Set(items.map((i) => i.track.id));
          const extra = recommendations.filter((t) => !known.has(t.id)).map((t) => makeItem(t, false, true));
          contextItems = [...items, ...extra];
          const extraIndices = extra.map((_, i) => items.length + i);
          order = [order[0]!, ...interleave(order.slice(1), extraIndices)];
        }
        set({ shuffle: mode, contextItems, order, orderIndex: order.indexOf(currentIndex) });
      },

      addToQueue: (tracks) =>
        set({ manualQueue: [...get().manualQueue, ...tracks.map((t) => makeItem(t, true))] }),
      playNext: (tracks) =>
        set({ manualQueue: [...tracks.map((t) => makeItem(t, true)), ...get().manualQueue] }),

      moveManual: (from, to) => set({ manualQueue: moveItems(get().manualQueue, from, to) }),

      moveUpcoming(from, to) {
        const s = get();
        const head = s.order.slice(0, s.orderIndex + 1);
        const upcoming = s.order.slice(s.orderIndex + 1);
        set({ order: [...head, ...moveItems(upcoming, from, to)] });
      },

      removeFromQueue(keys) {
        const s = get();
        const drop = new Set(keys);
        const head = s.order.slice(0, s.orderIndex + 1);
        const upcoming = s.order.slice(s.orderIndex + 1);
        const gone = new Set(upcoming.filter((i) => drop.has(s.contextItems[i]?.key ?? "")));
        set({
          manualQueue: s.manualQueue.filter((i) => !drop.has(i.key)),
          order: [...head, ...upcoming.filter((i) => !gone.has(i))],
          // Marked, so that rebuilding the order (shuffle) does not bring them back.
          contextItems:
            gone.size > 0
              ? s.contextItems.map((item, i) => (gone.has(i) ? { ...item, removed: true } : item))
              : s.contextItems,
        });
      },

      clearManualQueue: () => set({ manualQueue: [] }),

      resetQueue: () =>
        set({
          context: null,
          contextItems: [],
          order: [],
          orderIndex: 0,
          manualQueue: [],
          history: [],
          current: null,
          isPlaying: false,
          positionMs: 0,
          durationMs: 0,
          buffering: false,
        }),

      jumpTo(key) {
        const s = get();
        const manualIndex = s.manualQueue.findIndex((i) => i.key === key);
        if (manualIndex >= 0) {
          const item = s.manualQueue[manualIndex]!;
          set({
            current: item,
            manualQueue: s.manualQueue.slice(manualIndex + 1),
            history: pushHistory(s),
            positionMs: 0,
            durationMs: item.track.durationMs,
            isPlaying: true,
            startNonce: s.startNonce + 1,
          });
          return;
        }
        const orderIndex = s.order.findIndex((i) => s.contextItems[i]?.key === key);
        const item = s.contextItems[s.order[orderIndex] ?? -1];
        if (orderIndex < 0 || !item) return;
        set({
          current: item,
          orderIndex,
          history: pushHistory(s),
          positionMs: 0,
          durationMs: item.track.durationMs,
          isPlaying: true,
          startNonce: s.startNonce + 1,
        });
      },

      appendRecommendations(tracks) {
        const s = get();
        const known = new Set([...s.contextItems, ...s.history].map((i) => i.track.id));
        const extra = tracks.filter((t) => !known.has(t.id)).map((t) => makeItem(t, false, true));
        if (extra.length === 0) return;
        const start = s.contextItems.length;
        set({
          contextItems: [...s.contextItems, ...extra],
          order: [...s.order, ...extra.map((_, i) => start + i)],
        });
      },

      advanceTo(key) {
        const s = get();
        if (s.current?.key === key) {
          // Repeat-one: the same item started again.
          set({ positionMs: 0 });
          return;
        }
        const step = following(s);
        if (!step || step.item.key !== key) return;
        set({
          current: step.item,
          manualQueue: step.manual ? s.manualQueue.slice(1) : s.manualQueue,
          orderIndex: step.orderIndex,
          history: pushHistory(s),
          positionMs: 0,
          durationMs: step.item.track.durationMs,
        });
      },

      skipUpcoming(key) {
        const s = get();
        const step = following(s);
        if (!step || step.item.key !== key || s.current?.key === key) return;
        set(step.manual ? { manualQueue: s.manualQueue.slice(1) } : { orderIndex: step.orderIndex });
      },

      finished: () => set({ isPlaying: false, positionMs: 0, buffering: false }),

      setProgress: (positionMs, durationMs) =>
        set(durationMs === undefined ? { positionMs } : { positionMs, durationMs }),
      setBuffering: (buffering) => set({ buffering }),
    }),
    {
      name: NAME,
      version: 1,
      storage,
      // Persist the queue and transport settings; never resume playing on startup by itself.
      partialize: (s): PersistedPlayer => ({
        context: s.context,
        contextItems: s.contextItems,
        order: s.order,
        orderIndex: s.orderIndex,
        manualQueue: s.manualQueue,
        current: s.current,
        positionMs: s.positionMs,
        durationMs: s.durationMs,
        // A network speaker's volume must not become this computer's after a restart.
        volume: s.localVolume?.volume ?? s.volume,
        muted: s.localVolume?.muted ?? s.muted,
        shuffle: s.shuffle,
        repeat: s.repeat,
      }),
    },
  ),
);

let upcomingCache: {
  order: PlayerState["order"];
  orderIndex: number;
  items: PlayerState["contextItems"];
  result: QueueItem[];
} | null = null;

/**
 * Upcoming context items after the current one, in play order. Usable as a store selector: the
 * result is cached per input, so an unchanged queue returns the same array (a fresh array on every
 * call makes React re-render forever).
 */
export function upcomingContextItems(state: PlayerState): QueueItem[] {
  const c = upcomingCache;
  if (c && c.order === state.order && c.orderIndex === state.orderIndex && c.items === state.contextItems) {
    return c.result;
  }
  const result = state.order
    .slice(state.orderIndex + 1)
    .map((i) => state.contextItems[i]!)
    .filter(Boolean);
  upcomingCache = { order: state.order, orderIndex: state.orderIndex, items: state.contextItems, result };
  return result;
}

/** The item the engine should preload after the current one (repeat-one repeats the current item). */
export function peekNext(state: PlayerState): QueueItem | null {
  if (!state.current) return null;
  if (state.repeat === "one") return state.current;
  return following(state)?.item ?? null;
}

export type { QueueItem, PlayerState };
