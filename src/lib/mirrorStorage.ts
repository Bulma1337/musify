import { registerShutdownTask } from "@/app/windowClose";
import { inTauri } from "@/lib/platform";
import { writePersisted } from "@/lib/persist";

/**
 * Copies what only the WebView knows (panel sizes, zoom, lyrics offsets) into `webview.json` beside
 * the other settings. The next version of Musify has no WebView and takes it over from there.
 */
const FILE = "webview.json";
const KEY = "localStorage";
const PREFIX = "musify.";
const FIRST_MS = 5_000;
const REPEAT_MS = 60_000;

/** Every entry of ours, by its key. */
export function collectStorage(storage: Storage): Record<string, string> {
  const values: Record<string, string> = {};
  for (let i = 0; i < storage.length; i++) {
    const key = storage.key(i);
    const value = key?.startsWith(PREFIX) ? storage.getItem(key) : null;
    if (key && value !== null) values[key] = value;
  }
  return values;
}

export function startStorageMirror(): () => void {
  if (!inTauri) return () => {};
  let saved = "";
  const save = async () => {
    try {
      const values = collectStorage(localStorage);
      const text = JSON.stringify(values);
      if (text === saved) return;
      await writePersisted(FILE, KEY, values);
      saved = text;
    } catch (error) {
      console.warn("copying the layout failed", error);
    }
  };
  const first = setTimeout(() => void save(), FIRST_MS);
  const repeat = setInterval(() => void save(), REPEAT_MS);
  const unregister = registerShutdownTask(save);
  return () => {
    clearTimeout(first);
    clearInterval(repeat);
    unregister();
  };
}
