import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { cp, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { Resvg } from "@resvg/resvg-js";
import { WebSocketServer } from "ws";

async function fixture(t, slug, { replyState, replyPreview } = {}) {
  const root = await mkdtemp(join(tmpdir(), "studio-deck-"));
  const manifest = JSON.parse(await readFile("manifest.json"));
  const cwd = join(root, manifest.UUID + ".sdPlugin");
  await cp(join("dist", manifest.UUID + ".sdPlugin"), cwd, { recursive: true });
  const calls = [];
  const sessionFile = process.platform === "darwin"
    ? join(root, "Library", "Application Support", "Fay.Fay-Pixel-Studio-Rust", "stream-deck.session")
    : join(root, "Fay", "Fay Pixel Studio Rust", "data", "stream-deck.session");
  await mkdir(join(sessionFile, ".."), { recursive: true });
  let token = "C".repeat(36);
  const rotate = async () => {
    token = "D".repeat(36);
    await writeFile(sessionFile, token);
  };
  await writeFile(sessionFile, token);
  let code = 204;
  const pending = Promise.withResolvers();
  const studio = createServer((request, response) => {
    calls.push(request.url);
    if (request.url.startsWith("/native/")) {
      if (request.headers["x-fay-session"] !== token) return response.writeHead(403).end();
      const remaining = Number(request.headers["x-fay-deadline"]) - Date.now();
      if (!(remaining > 0 && remaining <= 2500)) return response.writeHead(408).end();
      if (request.url === "/native/ping") return response.writeHead(204).end();
      if (request.url === "/native/targets/social") {
        return response.writeHead(200).end(JSON.stringify([["Twitch", "Twitch"], ["YouTube", "YouTube"]]));
      }
      if (request.url === "/native/state" && replyState) return replyState(response);
      if (request.url.startsWith("/native/preview?") && replyPreview) return replyPreview(response, request.url);
      if (request.url === "/native/targets/scene") {
        return response.writeHead(200).end(JSON.stringify([["1 / Café + &", "Café + & (1)"], ["2 / Day", "Day (2)"]]));
      }
    }
    if (code === 0) return pending.resolve(response);
    response.writeHead(code, { Location: "/redirect" }).end();
  }).listen(0, "127.0.0.1");
  await once(studio, "listening");
  const host = new WebSocketServer({ host: "127.0.0.1", port: 0 });
  await once(host, "listening");
  const device = { id: "local", name: "test", size: { rows: 2, columns: 3 }, type: 0 };
  const info = {
    devices: [device], plugin: { uuid: manifest.UUID, version: manifest.Version },
    application: { language: "en", platform: "windows", version: "7.1.0.0" }
  };
  const child = spawn(process.execPath, [
    "--require", resolve("test/isolated.cjs"), manifest.CodePath, "-port", String(host.address().port),
    "-pluginUUID", "plugin", "-registerEvent", "registerPlugin", "-info", JSON.stringify(info)
  ], { cwd, env: { ...process.env, LOCALAPPDATA: root, HOME: root, TEST_HTTP_PORT: String(studio.address().port) }, stdio: "inherit" });
  t.after(async () => {
    if (child.exitCode === null && child.signalCode === null) {
      const exited = once(child, "exit");
      child.kill();
      await exited;
    }
    host.close();
    studio.close();
    await rm(root, { recursive: true, force: true, maxRetries: 3 });
  });

  const [ws] = await once(host, "connection");
  const messages = [];
  let settings = {}, globals = {};
  const sender = (action, context = action) => (event, payload, id) => ws.send(JSON.stringify({
    context, device: device.id, action: manifest.UUID + "." + action, event, payload, id
  }));
  const send = sender(slug, "key");
  ws.on("message", data => {
    const m = JSON.parse(data);
    messages.push(m);
    if (m.event === "getGlobalSettings") send("didReceiveGlobalSettings", { settings: globals }, m.id);
    if (m.event === "setGlobalSettings") globals = m.payload;
    if (m.event === "setSettings") settings = m.payload;
    if (m.event === "getSettings") send("didReceiveSettings", { settings }, m.id);
  });
  async function expect(event, check = () => true) {
    for (let i = 0; i < 150; i++) {
      const found = messages.find(m => m.event === event && check(m.payload, m.context));
      if (found) return found.payload;
      await new Promise(resolve => setTimeout(resolve, 15));
    }
    assert.fail("Expected " + event + ", saw " + messages.map(m => m.event).join(", "));
  }
  await expect("getGlobalSettings");
  const key = () => ({ settings, controller: "Keypad", coordinates: { column: 0, row: 0 }, isInMultiAction: false });
  send("willAppear", key());
  return { send, sender, expect, calls, key, messages, rotate, pending,
    setCode: value => { code = value; }, state: () => ({ settings, globals }) };
}

test("packaged action assigns, queues exactly once, rejects redirects and forgets a button", { timeout: 12000 }, async t => {
  const { send, expect, calls, key, messages, pending, state, setCode } = await fixture(t, "button");
  await expect("setTitle", p => p.title === "Set up");
  send("propertyInspectorDidAppear", {});
  await expect("sendToPropertyInspector");
  const path = "/action/" + "b".repeat(36) + "/scene?item=4+%2F+Day";
  const url = "http://127.0.0.1:18714" + path;
  send("sendToPlugin", { type: "add", url });
  const report = await expect("sendToPropertyInspector", p => p.buttons.length === 1);
  const { settings, globals } = state();
  assert.deepEqual(Object.keys(settings), ["ref"]);
  assert.ok(settings.ref);
  assert.equal(globals.buttons[settings.ref], url);
  assert.equal(report.buttons[0].label, "Scene / 4 / Day");
  assert.ok(!JSON.stringify(report).includes(path));
  assert.deepEqual(calls, []);
  send("keyDown", key());
  await expect("showOk");
  setCode(302);
  send("keyDown", key());
  await expect("showAlert");
  setCode(0);
  messages.length = 0;
  send("keyDown", key());
  const delay = await pending.promise;
  send("sendToPlugin", { type: "select", ref: "" });
  await expect("setSettings", p => !p.ref);
  delay.writeHead(204).end();
  send("sendToPlugin", { type: "select", ref: report.ref });
  await expect("setSettings", p => p.ref === report.ref);
  send("sendToPlugin", { type: "forget", ref: settings.ref });
  await expect("sendToPropertyInspector", p => p.status === "removed");
  assert.ok(!messages.some(m => m.event === "showOk" || m.payload?.status === "queued"));
  assert.deepEqual(state().globals.buttons, {});
  messages.length = 0;
  send("keyDown", key());
  await expect("showAlert");
  assert.deepEqual(calls, [path, path, path]);
});

test("Social keys store and send only the platform", { timeout: 10000 }, async t => {
  const { send, expect, calls, key, state } = await fixture(t, "social");
  send("propertyInspectorDidAppear", {});
  send("sendToPlugin", { type: "list" });
  await expect("sendToPropertyInspector", p => p.type === "targets" && p.options.length === 2);
  send("sendToPlugin", { type: "select", item: "Twitch" });
  await expect("sendToPropertyInspector", p => p.item === "Twitch");
  assert.deepEqual(state().settings, { item: "Twitch", label: "Twitch" });
  send("keyDown", key());
  await expect("showOk");
  assert.equal(calls.at(-1), "/native/run/social?item=Twitch");
});

test("Show Scene loads live choices, rejects missing targets and re-reads the Studio session", { timeout: 12000 }, async t => {
  const image = thumbnail("blue");
  const { send, expect, calls, key, state, messages, rotate } =
    await fixture(t, "scene", { replyPreview: res => preview(res, image) });
  await expect("setTitle", p => p.title === "Set up");
  send("keyDown", key());
  await expect("showAlert");
  assert.deepEqual(calls, []);
  send("propertyInspectorDidAppear", {});
  send("sendToPlugin", { type: "list" });
  const { options } = await expect("sendToPropertyInspector", p => p.type === "targets");
  await expect("sendToPropertyInspector", p => p.type === "preview" && p.enabled === true);
  assert.equal(options.length, 2);
  send("sendToPlugin", { type: "select", item: "Missing" });
  await expect("sendToPropertyInspector", p => p.type === "offline");
  assert.deepEqual(state().settings, {});
  send("sendToPlugin", { type: "select", item: options[0][0] });
  await expect("sendToPropertyInspector", p => p.item === options[0][0]);
  assert.deepEqual(state().settings, { item: "1 / Café + &", label: "Café + & (1)" });
  assert.ok(!JSON.stringify(messages).includes("C".repeat(36)));
  await expect("setImage", p => p.image === image);
  assert.ok(calls.includes("/native/preview?item=1+%2F+Caf%C3%A9+%2B+%26"));
  messages.length = 0;
  send("sendToPlugin", { type: "preview", enabled: false });
  await expect("setSettings", p => p.preview === false && p.item === options[0][0]);
  await expect("setImage", p => p.image === undefined);
  assert.ok(!messages.some(m => m.event === "setTitle"));
  assert.ok(!JSON.stringify(messages).includes("C".repeat(36)));
  await rotate();
  send("keyDown", key());
  await expect("showOk");
  assert.deepEqual(calls.filter(s => s.startsWith("/native/run/")), ["/native/run/scene?item=1+%2F+Caf%C3%A9+%2B+%26"]);
  const count = calls.length;
  send("sendToPlugin", { type: "select", item: options[1][0] });
  send("propertyInspectorDidDisappear", {});
  await expect("setSettings", p => p.item === options[1][0]);
  assert.equal(state().settings.preview, false);
  assert.equal(calls.length, count);
});

test("Pause works without configuration and reports declined commands", { timeout: 12000 }, async t => {
  const { send, expect, calls, key, setCode } = await fixture(t, "pause");
  send("propertyInspectorDidAppear", {});
  await expect("sendToPropertyInspector", p => p.type === "targets");
  setCode(409);
  send("keyDown", key());
  await expect("showAlert");
  setCode(204);
  send("keyDown", key());
  await expect("showOk");
  assert.deepEqual(calls, ["/native/ping", "/native/run/pause", "/native/run/pause"]);
});

test("scene navigation, board modes and lamp controls run without targets", { timeout: 12000 }, async t => {
  const slugs = ["previous-scene", "next-scene", "next", "clock", "date", "lamp", "alarm",
    "brightness-up", "brightness-down", "warmer", "cooler"];
  const { sender, expect, calls, key } = await fixture(t, "pause");
  for (const slug of slugs) {
    const send = sender(slug);
    send("willAppear", key());
    send("keyDown", { ...key(), settings: { item: "Ignored" } });
    await expect("showOk", (_, context) => context === slug);
  }
  assert.deepEqual(calls, slugs.map(slug => "/native/run/" + slug));
});

function stateReply(response, football, alerts) {
  response.writeHead(200).end(JSON.stringify({ "football-toggle": football, "alerts-toggle": alerts }));
}

function thumbnail(color, size = 144) {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}">
    <rect width="100%" height="100%" fill="${color}"/></svg>`;
  const png = new Resvg(svg, { font: { loadSystemFonts: false } }).render().asPng();
  return "data:image/png;base64," + png.toString("base64");
}

function preview(response, image, live = false) {
  response.writeHead(200).end(JSON.stringify({ image, live }));
}

test("scene previews share requests and skip identical live frames, then clear stale images", { timeout: 14000 }, async t => {
  const image = thumbnail("blue");
  const fixed = thumbnail("cyan");
  const updated = thumbnail("red");
  const liveTimes = [], staticTimes = [];
  const lost = Promise.withResolvers();
  const changed = Promise.withResolvers();
  const { sender, key, expect, messages, calls } = await fixture(t, "pause", {
    replyPreview(res, url) {
      if (url === "/native/preview?item=Live") {
        liveTimes.push(performance.now());
        if (liveTimes.length <= 2) return preview(res, image, true);
        lost.resolve();
        return res.writeHead(404).end();
      }
      staticTimes.push(performance.now());
      if (staticTimes.length === 1) return preview(res, fixed);
      changed.resolve();
      preview(res, updated);
    }
  });
  const live = sender("scene", "live"), copy = sender("scene", "copy"), other = sender("scene", "other");
  const scene = item => ({ ...key(), settings: { item, label: item } });
  const shown = (id, value) => expect("setImage", (p, context) => context === id && p.image === value);
  live("willAppear", scene("Live"));
  copy("willAppear", scene("Live"));
  other("willAppear", scene("Static"));
  await shown("live", image);
  await shown("copy", image);
  await shown("other", fixed);
  assert.deepEqual(calls, ["/native/preview?item=Live", "/native/preview?item=Static"]);
  assert.ok(staticTimes[0] - liveTimes[0] >= 75);
  messages.length = 0;
  await lost.promise;
  await shown("live", undefined);
  await shown("copy", undefined);
  assert.ok(!messages.some(m => m.event === "setImage" && m.payload.image === image));
  assert.ok(liveTimes[2] - liveTimes[0] >= 3900);
  await changed.promise;
  await shown("other", updated);
  assert.ok(staticTimes[1] - staticTimes[0] >= 4900);
  assert.equal(calls.length, 5);
});

test("a reassigned or hidden key ignores late previews and rejects malformed images", { timeout: 12000 }, async t => {
  const first = Promise.withResolvers(), last = Promise.withResolvers();
  const small = Promise.withResolvers(), urlReply = Promise.withResolvers();
  const blue = thumbnail("blue"), red = thumbnail("red");
  const { send, sender, key, expect, messages, calls } = await fixture(t, "scene", {
    replyPreview(res, url) {
      if (url.endsWith("Old")) return first.resolve(res);
      if (url.endsWith("New")) return preview(res, blue);
      if (url.endsWith("Small")) return small.resolve(res);
      if (url.endsWith("Url")) return urlReply.resolve(res);
      return last.resolve(res);
    }
  });
  const select = item => send("didReceiveSettings", { ...key(), settings: { item, label: item } });
  select("Old");
  const stale = await first.promise;
  select("New");
  await expect("setImage", p => p.image === blue);
  preview(stale, red);
  messages.length = 0;
  select("Small");
  preview(await small.promise, thumbnail("red", 32));
  sender("scene", "url")("willAppear", { ...key(), settings: { item: "Url" } });
  preview(await urlReply.promise, "https://example.invalid/preview.png");
  const lastKey = sender("scene", "last");
  lastKey("willAppear", { ...key(), settings: { item: "Last" } });
  const hidden = await last.promise;
  lastKey("willDisappear", key());
  await once(hidden, "close");
  preview(hidden, red);
  assert.ok(messages.some(m => m.event === "setImage" && m.context === "key" && m.payload.image === undefined));
  assert.ok(!messages.some(m => m.event === "setImage" && m.payload.image !== undefined));
  assert.deepEqual(calls, ["Old", "New", "Small", "Url", "Last"].map(item => "/native/preview?item=" + item));
});

test("visible toggle keys share one poll and follow external changes and session rotation", { timeout: 12000 }, async t => {
  const first = Promise.withResolvers();
  let reply = first.resolve;
  const { send, sender, key, expect, calls, messages, rotate } =
    await fixture(t, "football-toggle", { replyState: res => reply(res) });
  const alerts = sender("alerts-toggle");
  const copy = sender("football-toggle", "copy");
  alerts("willAppear", key());
  copy("willAppear", key());
  alerts("propertyInspectorDidAppear", {});
  alerts("sendToPlugin", { type: "list" });
  await expect("setImage", (_, context) => context === "copy");
  const initial = await first.promise;
  reply = res => stateReply(res, false, true);
  stateReply(initial, true, false);
  const enabled = (id, value) => expect("setState", (p, context) => context === id && p.state === Number(value));
  await enabled("key", true);
  await enabled("copy", true);
  await enabled("alerts-toggle", false);
  await expect("sendToPropertyInspector", (p, context) => context === "alerts-toggle" && p.enabled === false);
  assert.deepEqual(calls, ["/native/state"]);
  await rotate();
  await enabled("key", false);
  await enabled("copy", false);
  await enabled("alerts-toggle", true);
  await expect("sendToPropertyInspector", (p, context) => context === "alerts-toggle" && p.enabled === true);
  assert.deepEqual(calls, ["/native/state", "/native/state"]);
  assert.ok(!JSON.stringify(messages).includes("D".repeat(36)));
  alerts("propertyInspectorDidDisappear", {});
  for (const action of [send, copy, alerts]) action("willDisappear", key());
  await new Promise(resolve => setTimeout(resolve, 1200));
  assert.equal(calls.length, 2);
});

test("a press supersedes a pending snapshot and a refused toggle cannot flip the key", { timeout: 12000 }, async t => {
  const old = Promise.withResolvers();
  let reply = old.resolve;
  const { send, key, expect, calls, messages, setCode } = await fixture(t, "alerts-toggle", { replyState: res => reply(res) });
  send("propertyInspectorDidAppear", {});
  const stale = await old.promise;
  reply = res => stateReply(res, false, true);
  send("keyDown", key());
  await expect("showOk");
  await expect("setState", p => p.state === 1);
  await expect("sendToPropertyInspector", p => p.enabled === true);
  stateReply(stale, false, false);
  messages.length = 0;
  setCode(409);
  send("keyDown", key());
  await expect("showAlert");
  await expect("sendToPropertyInspector", p => p.enabled === true);
  assert.ok(!messages.some(m => m.event === "setState"));
  assert.deepEqual(calls, ["/native/state", "/native/run/alerts-toggle", "/native/state",
    "/native/run/alerts-toggle", "/native/state"]);
});

test("invalid or oversized state and lost authentication show unavailable until recovery", { timeout: 12000 }, async t => {
  let reply = res => stateReply(res, true, true);
  const { send, expect, messages } = await fixture(t, "football-toggle", { replyState: res => reply(res) });
  send("propertyInspectorDidAppear", {});
  await expect("setState", p => p.state === 1);
  for (const invalid of [
    res => stateReply(res, "false", false),
    res => res.writeHead(200).end(" ".repeat(1025) + '{"football-toggle":true,"alerts-toggle":true}'),
    res => res.writeHead(403).end()
  ]) {
    messages.length = 0;
    reply = invalid;
    send("sendToPlugin", { type: "list" });
    await expect("setImage", p => p.image === "images/football-toggle-offline.svg");
    await expect("setTitle", p => p.title === "Offline");
    await expect("sendToPropertyInspector", p => p.type === "state" && p.enabled === null);
    assert.ok(!messages.some(m => m.event === "setState"));
    reply = res => stateReply(res, false, true);
    send("sendToPlugin", { type: "list" });
    await expect("setState", p => p.state === 0);
    await expect("setImage", p => p.image === undefined);
    await expect("setTitle", p => p.title === undefined);
    await expect("sendToPropertyInspector", p => p.enabled === false);
  }
});
