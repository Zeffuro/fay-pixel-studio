import { build } from "esbuild";
import { actionImages, namedActions } from "./actions.mjs";
import { labels } from "./src/buttons.mjs";
import { Resvg } from "@resvg/resvg-js";
import { copyFile, mkdir, readFile, readdir, writeFile } from "node:fs/promises";

const manifest = JSON.parse(await readFile("manifest.json"));
manifest.Actions.unshift(...namedActions(manifest.UUID));
const out = "dist/" + manifest.UUID + ".sdPlugin";
for (const dir of ["bin", "images", "ui"]) await mkdir(out + "/" + dir, { recursive: true });

const assets = [
  "ui/native.js", "ui/native.html", "ui/index.html", "ui/style.css", "ui/inspector.js", "ui/common.js",
  "images/category.svg", "images/button.svg", "images/key.svg"
];
const images = actionImages();
const languages = ["de", "es", "fr", "ja", "ko", "zh_CN", "zh_TW"];
const allowed = new Set([
  ...assets,
  ...Object.keys(images).map(name => "images/" + name),
  ...languages.map(language => language + ".json"),
  "ui/i18n.js", "manifest.json", manifest.CodePath,
  "images/plugin.png", "images/plugin@2x.png", "LICENSE.txt", "THIRD-PARTY.txt"
]);
for (const path of await readdir(out, { recursive: true })) {
  if (!["bin", "images", "ui"].includes(path) && !allowed.has(path.replaceAll("\\", "/"))) {
    throw new Error("Unexpected file in plugin staging directory: " + path);
  }
}
await writeFile(out + "/manifest.json", JSON.stringify(manifest, null, 2));
const catalogs = {};
for (const language of languages) {
  const { Description, actions, Localization } = JSON.parse(await readFile("locales/" + language + ".json"));
  const Actions = {};
  const buttons = {};
  for (const { UUID } of manifest.Actions) {
    const slug = UUID.split(".").pop();
    const [Name, Tooltip] = actions[slug];
    Actions[UUID] = { Name, Tooltip };
    if (labels[slug]) buttons[labels[slug]] = Name;
  }
  catalogs[language] = { Localization, buttons };
  await writeFile(out + "/" + language + ".json", JSON.stringify({ Description, ...Actions, Localization }, null, 2));
}
const i18n = await readFile("ui/i18n.js", "utf8");
await writeFile(out + "/ui/i18n.js", "const catalogs = " + JSON.stringify(catalogs) + ";\n" + i18n);
for (const [name, data] of Object.entries(images)) await writeFile(out + "/images/" + name, data);
for (const path of assets) {
  await copyFile(path, out + "/" + path);
}
const svg = await readFile("images/plugin.svg");
for (const width of [256, 512]) {
  const logo = new Resvg(svg, { fitTo: { mode: "width", value: width } });
  await writeFile(out + "/images/plugin" + (width === 512 ? "@2x" : "") + ".png", logo.render().asPng());
}
await copyFile("../../LICENSE", out + "/LICENSE.txt");
const { metafile } = await build({
  entryPoints: ["src/plugin.mjs"], outfile: out + "/" + manifest.CodePath,
  platform: "node", target: "node24", format: "cjs", bundle: true, metafile: true,
  external: ["bufferutil", "utf-8-validate"]
});
const { packages } = JSON.parse(await readFile("package-lock.json"));
const bundled = new Set();
for (const { inputs } of Object.values(metafile.outputs)) {
  for (const [file, { bytesInOutput }] of Object.entries(inputs)) {
    if (!bytesInOutput || !file.startsWith("node_modules/")) continue;
    const path = file.match(/^.*node_modules\/(?:@[^/]+\/)?[^/]+/)[0];
    bundled.add(path);
  }
}
const licenses = [];
for (const path of [...bundled].sort()) {
  const { name, version, license } = JSON.parse(await readFile(path + "/package.json"));
  const entry = packages[path];
  if (entry?.version !== version || entry.dev || entry.license !== "MIT" || license !== "MIT") {
    throw new Error("Review bundled dependency and notices for " + path);
  }
  const text = await readFile(path + "/LICENSE", "utf8");
  if (!text.trim()) throw new Error("Empty license for " + path);
  licenses.push(`${name} ${version}\n${text}`);
}
licenses.push(await readFile("credits.txt", "utf8"));
await writeFile(out + "/THIRD-PARTY.txt", licenses.join("\n\n"));
