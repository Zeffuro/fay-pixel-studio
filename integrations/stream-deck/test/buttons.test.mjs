import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { Resvg } from "@resvg/resvg-js";
import { labels, origin, parseButton, dispatch } from "../src/buttons.mjs";
import { namedActions, actionImages } from "../actions.mjs";

const base = origin + "/action/" + "a".repeat(36) + "/";

test("covers the Studio action list and preserves encoded target bytes", async () => {
  const rust = await readFile("../../apps/studio/src/deck.rs", "utf8");
  const actions = [...rust.split("const ACTIONS:")[1].split("];")[0].matchAll(/\("([a-z-]+)",/g)];
  assert.deepEqual(actions.map(match => match[1]).sort(), Object.keys(labels).sort());
  const manifest = JSON.parse(await readFile("dist/com.zeffuro.fay-pixel-studio.sdPlugin/manifest.json"));
  const visible = manifest.Actions.filter(entry => entry.VisibleInActionsList !== false);
  assert.deepEqual(visible, namedActions(manifest.UUID));
  assert.deepEqual(visible.map(a => a.UUID.split(".").pop()).sort(), Object.keys(labels).sort());
  const images = actionImages();
  const toggles = visible.filter(a => a.States.length === 2);
  assert.deepEqual(toggles.map(a => a.UUID.split(".").pop()).sort(), ["alerts-toggle", "football-toggle"]);
  assert.ok(toggles.every(a => a.DisableAutomaticStates));
  assert.equal(new Set(Object.values(images)).size, actions.length * 2 + toggles.length * 2);
  for (const [action, name] of Object.entries(labels)) {
    const named = ["scene", "cue", "playlist", "test-alert", "social"].includes(action);
    const target = "?item=Sc%C3%A8ne+%2F+A%2BB%26%7E";
    const url = base + action + (named ? target : "");
    const result = parseButton(url);
    assert.equal(result.path, url.slice(origin.length));
    assert.equal(result.label, named ? name + " / Scène / A+B&~" : name);
    assert.equal(parseButton(base + action + (named ? "" : target)), null);
  }
});

test("all action icons render at their native sizes and are distinct", () => {
  const icons = new Set();
  for (const [file, svg] of Object.entries(actionImages())) {
    const size = /-(?:key|on|offline)\.svg$/.test(file) ? 72 : 20;
    const image = new Resvg(svg, { font: { loadSystemFonts: false } }).render();
    assert.equal(image.width, size, file);
    assert.equal(image.height, size, file);
    const png = image.asPng().toString("base64");
    assert.ok(!icons.has(png), file);
    icons.add(png);
  }
});

test("rejects foreign, incomplete and malformed URLs before contacting Studio", async () => {
  for (const input of [
    null, {}, base.replace("127.0.0.1", "localhost") + "next", base.replace("18714", "18714@other") + "next",
    base + "other", base + "scene", base + "next\n", base + "scene?item=foo&item=bar",
    base + "scene?item=hi#ignored", base + "scene?item=%xz", base + "scene?item=" + "a".repeat(4096)
  ]) assert.equal(await dispatch(input, () => assert.fail("unexpected request")), false);
});
