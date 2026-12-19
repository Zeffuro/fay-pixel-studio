import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

process.chdir(fileURLToPath(new URL("..", import.meta.url)));
const metadata = JSON.parse(execFileSync("cargo", [
  "metadata", "--locked", "--format-version", "1", "--all-features",
], { maxBuffer: 64 * 1024 * 1024 }));
const read = path => readFileSync(path, "utf8").replace(/\r\n/g, "\n").trim();
const extra = name => read("scripts/notices/" + name + ".txt");
const notices = new Map();
const index = [];
const filePattern = /^(copying|licen[cs]es?|notice|unlicen[cs]e|copyright|authors|patents)(?:[.\-_ ]|$)/i;
const nested = {
  "aws-lc-sys": ["aws-lc/LICENSE", "aws-lc/third_party/fiat/LICENSE"],
  fontdue: ["licenses/rust-lang/libm", "licenses/xi-editor/xi-unicode"],
  rfd: ["src/backend/xdg_desktop_portal/window_identifier/LICENSE"],
  ring: ["third_party/fiat/LICENSE", "src/polyfill/once_cell/LICENSE-APACHE",
    "src/polyfill/once_cell/LICENSE-MIT"],
  "tracing-core": ["src/spin/LICENSE"],
  "wayland-protocols": ["protocols/COPYING"],
  "wayland-protocols-plasma": ["plasma-wayland-protocols/COPYING.LIB"],
};

function missing(pkg) {
  switch (pkg.name) {
    case "clipboard-win": return [extra("BSL-1.0")];
    case "hexf-parse": return [extra("CC0-1.0")];
    case "rsqlite-vfs": return [extra("rsqlite-vfs")];
    case "dispatch": return [extra("objc2-MIT")];
  }
  if (/^(objc2(-.*)?|objc-sys|block2|dispatch2)$/.test(pkg.name)) {
    return [extra("objc2-MIT"), extra("objc2")];
  }
  if (pkg.license.includes("Apache-2.0")) return [read("scripts/notices/Apache-2.0.txt")];
  throw new Error("Missing notice for " + pkg.name);
}

for (const pkg of metadata.packages.filter(p => p.source)) {
  if (!pkg.license || pkg.source !== "registry+https://github.com/rust-lang/crates.io-index") {
    throw new Error("Review source and license for " + pkg.name);
  }
  const id = pkg.name + " " + pkg.version;
  const dir = dirname(pkg.manifest_path);
  const files = readdirSync(dir, { withFileTypes: true })
    .filter(f => f.isFile() && filePattern.test(f.name)).map(f => f.name).sort();
  const texts = files.length ? files.map(file => read(join(dir, file))) : missing(pkg);
  for (const file of nested[pkg.name] ?? []) texts.push(read(join(dir, file)));
  if (pkg.name.startsWith("wayland-")) {
    const files = readdirSync(dir, { recursive: true }).map(path => path.replaceAll("\\", "/"));
    for (const path of files.filter(p => p.endsWith(".xml") && !p.startsWith("tests/")).sort()) {
      for (const [, body] of read(join(dir, path)).matchAll(/<copyright>([\s\S]*?)<\/copyright>/g)) {
        texts.push(path + "\n" + body.trim().replace(/^<!\[CDATA\[|\]\]>$/g, "").trim());
      }
    }
  }
  const entries = [];
  for (const text of new Set(texts)) {
    if (!text || text.includes("\uFFFD")) throw new Error("Invalid notice for " + id);
    if (!notices.has(text)) notices.set(text, notices.size + 1);
    entries.push(notices.get(text));
  }
  index.push(id + " | " + pkg.license + " | " + entries.join(", "));
  if (!files.length && pkg.authors.length) index.push("    " + pkg.authors.join(", "));
}

const output = [
  "Rust dependencies, including optional, build-only and other-platform packages",
  "Source archives: https://static.crates.io/crates/NAME/NAME-VERSION.crate",
  "See THIRD_PARTY.md for license choices, fonts and other components.",
  "", "Package | Declared license | Notice numbers", ...index,
  ...Array.from(notices, ([text, number]) => "\n---- " + number + " ----\n\n" + text),
].join("\n") + "\n";
const path = "THIRD-PARTY.txt";
if (process.argv.includes("--check")) {
  if (read(path) !== output.trim()) throw new Error("Review and regenerate " + path);
} else {
  writeFileSync(path, output);
}
console.log(index.filter(line => !line.startsWith(" ")).length + " dependencies, " + notices.size + " notices");
