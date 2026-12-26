import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { createContext, runInContext } from "node:vm";

const root = "dist/com.zeffuro.fay-pixel-studio.sdPlugin/";
const read = file => readFile(root + file, "utf8");
const { Actions } = JSON.parse(await read("manifest.json"));
const languages = ["de", "fr", "es", "ja", "ko", "zh_CN", "zh_TW"];

test("packaged translations cover each action, inspector message and accessible label", async () => {
  const keys = new Set(["Scene", "Playlist", "Playlist cue", "Test alert", "Platform", "Unavailable", "On", "Off"]);
  for (const page of ["native", "index"]) {
    const html = await read("ui/" + page + ".html");
    assert.match(html, /src="i18n.js"[\s\S]*src="common.js"[\s\S]*src="(native|inspector).js"/);
    for (const [, value] of html.matchAll(/data-i18n>([^<]+)</g)) keys.add(value.replaceAll("&gt;", ">"));
    for (const [, value] of html.matchAll(/(?:aria-label|placeholder)="([^"]+)"/g)) keys.add(value);
  }
  for (const script of ["common", "native", "inspector"]) {
    const js = await read("ui/" + script + ".js");
    for (const [, value] of js.matchAll(/\bt\("([^"]+)"/g)) keys.add(value);
  }
  for (const language of languages) {
    const catalog = JSON.parse(await read(language + ".json"));
    for (const { UUID, Name, Tooltip } of Actions) {
      const action = catalog[UUID];
      assert.ok(action?.Name.trim() && action.Tooltip.trim(), UUID);
      assert.notEqual(action.Name, Name);
      assert.notEqual(action.Tooltip, Tooltip);
    }
    assert.deepEqual(new Set(Object.keys(catalog.Localization)), keys);
    for (const [key, text] of Object.entries(catalog.Localization)) {
      assert.ok(text.trim(), key);
      assert.equal(text.includes("{label}"), key.includes("{label}"), key);
    }
  }
});

async function inspector(script, language, slug) {
  const fields = {};
  const refresh = { textContent: "Refresh" };
  const document = {
    documentElement: { lang: "en" },
    getElementById: id => fields[id] ??= {
      value: "", dataset: {}, classList: { toggle() {} },
      replaceChildren(option) { this.options = this.selectedOptions = [option]; },
      add(option) { this.options.push(option); }
    },
    querySelectorAll: selector => selector === "[data-i18n]" ? [refresh] : []
  };
  const sent = [];
  let socket;
  const context = createContext({
    document, window: {},
    WebSocket: class {
      constructor() { socket = this; }
      send(data) { sent.push(JSON.parse(data)); }
    },
    Option: class { constructor(text, value) { Object.assign(this, { text, value }); } }
  });
  runInContext(await read("ui/i18n.js"), context);
  runInContext(await read("ui/common.js"), context);
  runInContext(await read("ui/" + script + ".js"), context);
  context.window.connectElgatoStreamDeckSocket(0, "key", "register",
    JSON.stringify({ application: { language } }), JSON.stringify({ action: "plugin." + slug }));
  socket.onopen();
  const send = payload => socket.onmessage({
    data: JSON.stringify({ event: "sendToPropertyInspector", payload })
  });
  return { send, sent, fields, refresh, lang: document.documentElement.lang };
}

test("inspector uses host language, preserves user labels and falls back to English", async () => {
  const { send, fields, refresh, lang } = await inspector("native", "fr-CA", "scene");
  assert.equal(lang, "fr");
  assert.equal(refresh.textContent, "Actualiser");
  send({ type: "targets", options: [["one", "Café $& / {label}"]], item: "one" });
  assert.equal(fields.label.textContent, "Scène");
  assert.ok(fields.status.textContent.endsWith("Café $& / {label}"));
  send({ type: "targets", options: [], item: "one" });
  assert.equal(fields.status.textContent, "Cette cible est absente du projet actuel.");
  const other = await inspector("native", "ru", "pause");
  other.send({ type: "result", ok: false });
  assert.equal(other.lang, "en");
  assert.equal(other.fields.status.textContent, "Action unavailable. Check Studio and refresh.");
});

test("both inspectors honor Stream Deck locales and distinguish Chinese scripts", async () => {
  for (const [host, language, refresh, scene] of [
    ["ja", "ja", "更新", "シーン"],
    ["ko-KR", "ko", "새로 고침", "장면"],
    ["zh_CN", "zh-CN", "刷新", "场景"],
    ["zh_TW", "zh-TW", "重新整理", "場景"],
    ["ZH-cn", "zh-CN", "刷新", "场景"],
    ["zh-Hant-TW", "zh-TW", "重新整理", "場景"],
    ["zh-Hans", "zh-CN", "刷新", "场景"],
    ["ru-RU", "en", "Refresh", "Scene"]
  ]) {
    const native = await inspector("native", host, "scene");
    native.send({ type: "targets", options: [], item: "" });
    assert.equal(native.lang, language, host);
    assert.equal(native.refresh.textContent, refresh, host);
    assert.equal(native.fields.label.textContent, scene, host);
    const saved = await inspector("inspector", host, "button");
    saved.send({ buttons: [{ id: "1", label: "Scene / 7 / 雪 $&" }], ref: "1" });
    assert.equal(saved.lang, language, host);
    assert.ok(saved.fields.status.textContent.includes(scene), host);
    assert.ok(saved.fields.status.textContent.includes(" / 7 / 雪 $&"), host);
  }
});

test("localized toggle keeps its CSS state and saved buttons keep their target names", async () => {
  const toggle = await inspector("native", "de", "football-toggle");
  toggle.send({ type: "state", enabled: true });
  assert.equal(toggle.fields.toggle.textContent, "Live-Fußball (Ein)");
  assert.equal(toggle.fields.toggle.dataset.state, "On");
  toggle.send({ type: "state", enabled: null });
  assert.match(toggle.fields.status.textContent, /Einstellungen > Stream Deck/);
  const saved = await inspector("inspector", "es", "button");
  saved.send({ buttons: [{ id: "1", label: "Scene / 7 / Scene" }], ref: "1" });
  assert.equal(saved.fields.status.textContent, "Asignación: Mostrar escena / 7 / Scene");
  saved.send({ buttons: [], status: "invalid" });
  assert.equal(saved.fields.status.textContent, "Pega una URL de botón válida de Studio.");
});

test("both pickers filter missing choices and preserve their selection messages", async () => {
  for (const [script, slug, field] of [["native", "scene", "item"], ["inspector", "button", "ref"]]) {
    const { send, sent, fields } = await inspector(script, "en", slug);
    const envelope = { event: "sendToPlugin", action: "plugin." + slug, context: "key" };
    assert.deepEqual(sent, [
      { event: "register", uuid: "key" },
      { ...envelope, payload: { type: "list" } }
    ]);
    const options = [["a", "One"], ["b", "Two"]];
    if (script === "native") send({ type: "targets", options, item: "a" });
    else send({ buttons: options.map(([id, label]) => ({ id, label })), ref: "a" });
    assert.equal(fields.choice.options[0].disabled, script === "native");
    fields.filter.value = "missing";
    fields.filter.oninput();
    assert.equal(fields.choice.value, "");
    assert.ok(fields.prev.disabled && fields.next.disabled && fields.choice.disabled);
    fields.filter.value = " TWO ";
    fields.filter.oninput();
    assert.equal(fields.choice.options.length, 2);
    fields.choice.value = fields.choice.options[1].value;
    fields.choice.onchange();
    assert.deepEqual(sent.at(-1), { ...envelope, payload: { type: "select", [field]: "b" } });
  }
});
