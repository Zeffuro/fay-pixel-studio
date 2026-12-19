import deck, { SingletonAction } from "@elgato/streamdeck";
import { toggles } from "./buttons.mjs";
import { removeSceneKey, sceneSettings, setSceneKey } from "./previews.mjs";
import { run, targets, targeted } from "./studio.mjs";
import { refreshToggles, unwatch, watch } from "./toggles.mjs";

function caption(slug, settings) {
  const label = String(settings.label || "").replace(/\s+/gu, " ").trim();
  if (!label) return settings.item ? undefined : "Set up";
  if (slug === "cue") return "Cue " + String(settings.item ?? "").split(" / ").at(-1);
  const text = slug === "scene" ? label.replace(/ \([^)]*\)$/, "")
    : slug === "test-alert" ? label.split(" / ").at(-1) : label;
  const chars = Array.from(text);
  return chars.length > 9 ? chars.slice(0, 5).join("") + "…" + chars.slice(-3).join("") : text;
}

export class StudioAction extends SingletonAction {
  constructor(slug) {
    super();
    this.slug = slug;
    this.manifestId = "com.zeffuro.fay-pixel-studio." + slug;
    this.named = targeted.has(slug);
    this.toggle = toggles.has(slug);
  }

  presses = new Map();
  refreshes = new Map();

  async configure(action, settings) {
    if (!this.named) return;
    await Promise.all([
      action.setTitle(caption(this.slug, settings)),
      this.slug === "scene" && setSceneKey(action, settings)
    ]);
  }

  onWillAppear({ action, payload }) {
    if (this.toggle) return watch(action, this.slug);
    return this.configure(action, payload.settings);
  }

  onWillDisappear({ action }) {
    if (this.toggle) unwatch(action);
    if (this.slug === "scene") removeSceneKey(action);
    this.presses.delete(action.id);
    this.refreshes.delete(action.id);
    if (this.catalog?.id === action.id) this.catalog = undefined;
  }

  onPropertyInspectorDidAppear({ action }) {
    return this.refresh(action);
  }

  async onDidReceiveSettings({ action, payload }) {
    this.presses.delete(action.id);
    await this.configure(action, payload.settings);
    if (deck.ui.action?.id === action.id) await this.refresh(action);
  }

  async refresh(action, requested) {
    if (this.toggle) return refreshToggles();
    const epoch = Symbol();
    this.refreshes.set(action.id, epoch);
    const current = () => deck.ui.action?.id === action.id && this.refreshes.get(action.id) === epoch;
    try {
      if (this.slug === "scene" && current() && requested === undefined) {
        await deck.ui.sendToPropertyInspector({ type: "preview", enabled: sceneSettings(action)?.preview !== false });
      }
      const options = requested === undefined ? await targets(this.slug)
        : this.catalog?.id === action.id ? this.catalog.options : [];
      if (!current()) return;
      let settings;
      if (requested === undefined) {
        settings = sceneSettings(action) ?? await action.getSettings();
      } else {
        const match = options.find(([id]) => id === requested);
        if (!match && requested !== "") throw new Error("Unavailable");
        settings = match ? { item: match[0], label: match[1] } : {};
        if (sceneSettings(action)?.preview === false) settings.preview = false;
        this.presses.delete(action.id);
        await Promise.all([action.setSettings(settings), this.configure(action, settings)]);
      }
      if (current()) {
        this.catalog = { id: action.id, options };
        await deck.ui.sendToPropertyInspector({ type: "targets", options, item: settings.item ?? "" });
      }
    } catch {
      if (current()) await deck.ui.sendToPropertyInspector({ type: "offline" });
    }
  }

  onSendToPlugin({ action, payload }) {
    if (deck.ui.action?.id !== action.id) return;
    if (payload?.type === "list") return this.refresh(action);
    if (this.slug === "scene" && payload?.type === "preview" && typeof payload.enabled === "boolean") {
      const settings = { ...sceneSettings(action), preview: payload.enabled };
      return Promise.all([action.setSettings(settings), setSceneKey(action, settings)]);
    }
    if (this.named && payload?.type === "select" && typeof payload.item === "string") {
      return this.refresh(action, payload.item);
    }
  }

  async onKeyDown({ action, payload }) {
    const request = Symbol();
    this.presses.set(action.id, request);
    const ok = await run(this.slug, payload.settings.item).catch(() => false);
    if (this.toggle) refreshToggles(true);
    if (this.presses.get(action.id) !== request) return;
    this.presses.delete(action.id);
    if (ok) await action.showOk();
    else await action.showAlert();
    if (deck.ui.action?.id === action.id) await deck.ui.sendToPropertyInspector({ type: "result", ok });
  }
}
