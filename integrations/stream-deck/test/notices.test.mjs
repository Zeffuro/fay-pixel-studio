import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const root = "dist/com.zeffuro.fay-pixel-studio.sdPlugin/";

test("the installer includes the full notices for every runtime dependency", async () => {
  const notices = await readFile(root + "THIRD-PARTY.txt", "utf8");
  assert.ok(notices.includes(await readFile("credits.txt", "utf8")));
  const { packages } = JSON.parse(await readFile("package-lock.json"));
  for (const [path, entry] of Object.entries(packages)) {
    if (!path || entry.dev) continue;
    const { name, version } = JSON.parse(await readFile(path + "/package.json"));
    const text = await readFile(path + "/LICENSE", "utf8");
    assert.ok(notices.includes(`${name} ${version}\n${text}`), name);
  }
});

test("the installer includes the project license", async () => {
  assert.deepEqual(await readFile(root + "LICENSE.txt"), await readFile("../../LICENSE"));
});
