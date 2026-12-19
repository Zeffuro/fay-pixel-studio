import { readPreview } from "./studio.mjs";

const keys = new Map();
const scenes = new Map();
let timer, pending, earliest = 0;

export function sceneSettings(action) {
  return keys.get(action.id)?.settings;
}

export function removeSceneKey(action) {
  const scene = keys.get(action.id)?.scene;
  keys.delete(action.id);
  if (!scene) return;
  scene.actions.delete(action.id);
  if (!scene.actions.size) {
    scenes.delete(scene.item);
    if (pending === scene) scene.controller.abort();
    schedule();
  }
}

export function setSceneKey(action, settings) {
  const enabled = settings.preview !== false && typeof settings.item === "string";
  const item = enabled && settings.item ? settings.item : undefined;
  const previous = keys.get(action.id);
  if (previous?.action === action && previous.scene?.item === item) {
    previous.settings = settings;
    return;
  }
  removeSceneKey(action);
  let scene;
  if (item) {
    scene = scenes.get(item) ?? { item, actions: new Map(), due: performance.now() };
    scenes.set(item, scene);
    scene.actions.set(action.id, action);
    schedule();
  }
  keys.set(action.id, { action, scene, settings });
  if (previous?.action === action && previous.scene?.image === scene?.image) return;
  return action.setImage(scene?.image);
}

// Keep a gap between thumbnail requests for commands on Studio's shared listener.
function schedule() {
  clearTimeout(timer);
  if (pending || !scenes.size) return;
  let next;
  for (const scene of scenes.values()) {
    if (!next || scene.due < next.due) next = scene;
  }
  const delay = Math.max(earliest, next.due) - performance.now();
  timer = setTimeout(load, Math.max(1, delay), next);
}

async function load(scene) {
  pending = scene;
  scene.controller = new AbortController();
  const result = await readPreview(scene.item, scene.controller.signal).catch(() => null);
  pending = undefined;
  earliest = performance.now() + 100;
  scene.due = performance.now() + (result?.live ? 2000 : 5000);
  schedule();
  if (scene.controller.signal.aborted || scene.image === result?.image) return;
  scene.image = result?.image;
  await Promise.all([...scene.actions.values()].map(action => action.setImage(scene.image)));
}
