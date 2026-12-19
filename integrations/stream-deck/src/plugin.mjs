import deck, { SingletonAction } from "@elgato/streamdeck";
import { randomUUID } from "node:crypto";
import { dispatch, labels, parseButton } from "./buttons.mjs";
import { StudioAction } from "./native.mjs";

class StudioButton extends SingletonAction {
  manifestId = "com.zeffuro.fay-pixel-studio.button";
  buttons = new Map();
  edits = Promise.resolve();
  results = new Map();

  async load() {
    const { buttons } = await deck.settings.getGlobalSettings();
    for (const [id, url] of Object.entries(buttons ?? {})) {
      if (parseButton(url)) this.buttons.set(id, url);
    }
  }

  async title(action, ref) {
    const button = parseButton(this.buttons.get(ref));
    await action.setTitle(button?.name ?? "Set up");
  }

  async onWillAppear({ action, payload }) {
    await this.ready;
    await this.title(action, payload.settings.ref);
  }

  async onDidReceiveSettings({ action, payload }) {
    await this.ready;
    this.results.delete(action.id);
    await this.title(action, payload.settings.ref);
    await this.report(action);
  }

  onWillDisappear({ action }) {
    this.results.delete(action.id);
  }

  async onKeyDown({ action, payload }) {
    await this.ready;
    const request = { ref: payload.settings.ref };
    this.results.set(action.id, request);
    const ok = await dispatch(this.buttons.get(request.ref));
    if (this.results.get(action.id) !== request) return;
    request.status = ok ? "queued" : "failed";
    if (ok) await action.showOk();
    else await action.showAlert();
    await this.report(action);
  }

  async report(action, error) {
    if (deck.ui.action?.id !== action.id) return;
    const { ref } = await action.getSettings();
    if (deck.ui.action?.id !== action.id) return;
    const buttons = Array.from(this.buttons, ([id, url]) => ({ id, label: parseButton(url).label }));
    const result = this.results.get(action.id);
    const status = result?.ref === ref ? result?.status : undefined;
    await deck.ui.sendToPropertyInspector({ buttons, ref, status: error ?? status });
  }

  onPropertyInspectorDidAppear({ action }) {
    return this.ready.then(() => this.report(action));
  }

  onSendToPlugin({ action, payload }) {
    this.edits = this.edits.then(async () => {
      await this.ready;
      if (deck.ui.action?.id !== action.id) return;
      let ref = payload?.ref;
      switch (payload?.type) {
        case "list":
          return this.report(action);
        case "add": {
          if (!parseButton(payload.url)) return this.report(action, "invalid");
          ref = Array.from(this.buttons.keys()).find(id => this.buttons.get(id) === payload.url);
          if (!ref) {
            if (this.buttons.size >= 1024) return this.report(action, "full");
            ref = randomUUID();
            const updated = new Map(this.buttons).set(ref, payload.url);
            await deck.settings.setGlobalSettings({ buttons: Object.fromEntries(updated) });
            this.buttons = updated;
          }
          break;
        }
        case "select":
          if (ref !== "" && !this.buttons.has(ref)) return this.report(action, "invalid");
          break;
        case "forget": {
          if (!this.buttons.has(ref)) return this.report(action, "invalid");
          const updated = new Map(this.buttons);
          updated.delete(ref);
          await deck.settings.setGlobalSettings({ buttons: Object.fromEntries(updated) });
          this.buttons = updated;
          for (const key of this.actions) {
            if ((await key.getSettings()).ref === ref) {
              this.results.delete(key.id);
              await this.title(key);
            }
          }
          return this.report(action, "removed");
        }
        default:
          return;
      }
      this.results.delete(action.id);
      await action.setSettings(ref ? { ref } : {});
      await this.title(action, ref);
      return this.report(action);
    }).catch(() => this.report(action, "failed"));
    return this.edits;
  }
}

const button = new StudioButton();
for (const slug of Object.keys(labels)) deck.actions.registerAction(new StudioAction(slug));
deck.actions.registerAction(button);
button.ready = button.load();
deck.connect();
