import deck from "@elgato/streamdeck";
import { readState } from "./studio.mjs";

const visible = new Map();
let timer, pending;

export function watch(action, slug) {
  visible.set(action.id, { action, slug });
  refreshToggles();
  return action.setImage("images/" + slug + "-offline.svg");
}

export function unwatch(action) {
  visible.delete(action.id);
  if (!visible.size) {
    clearTimeout(timer);
    pending?.abort();
  }
}

export function refreshToggles(afterPress = false) {
  if (!visible.size) return;
  clearTimeout(timer);
  if (!pending) return poll();
  if (afterPress) pending.abort();
}

async function poll() {
  pending = new AbortController();
  const state = await readState(pending.signal).catch(() => null);
  const cancelled = pending.signal.aborted;
  pending = undefined;
  if (!visible.size) return;
  if (cancelled) return poll();
  const updates = [];
  for (const key of visible.values()) {
    const { action, slug } = key;
    const enabled = state?.[slug] ?? null;
    if (enabled !== key.enabled) {
      if (enabled === null) {
        updates.push(action.setImage("images/" + slug + "-offline.svg"), action.setTitle("Offline"));
      } else {
        updates.push(action.setState(Number(enabled)));
        if (key.enabled == null) updates.push(action.setImage(), action.setTitle());
      }
      key.enabled = enabled;
    }
    if (deck.ui.action === action) {
      updates.push(deck.ui.sendToPropertyInspector({ type: "state", enabled }));
    }
  }
  timer = setTimeout(poll, 1000);
  await Promise.all(updates);
}
