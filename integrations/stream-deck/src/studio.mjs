import { readFile } from "node:fs/promises";
import { get } from "node:http";
import { homedir } from "node:os";
import { join } from "node:path";
import { toggles } from "./buttons.mjs";

export const targeted = new Set(["scene", "playlist", "cue", "test-alert", "social"]);

export function sessionPath(platform = process.platform, local = process.env.LOCALAPPDATA) {
  if (platform === "darwin") {
    return join(homedir(), "Library", "Application Support", "Fay.Fay-Pixel-Studio-Rust", "stream-deck.session");
  }
  if (!local) throw new Error("Missing user data directory");
  return join(local, "Fay", "Fay Pixel Studio Rust", "data", "stream-deck.session");
}

export async function session() {
  const token = (await readFile(sessionPath(), "ascii")).trim();
  if (!/^[\w-]{36}$/.test(token)) throw new Error("Invalid Studio session");
  return token;
}

async function request(path, limit = 0, signal) {
  const token = await session();
  const timeout = AbortSignal.timeout(2500);
  return new Promise((resolve, reject) => {
    const req = get({
      hostname: "127.0.0.1", port: 18714, agent: false, path,
      headers: { "X-Fay-Session": token, "X-Fay-Deadline": String(Date.now() + 2000) },
      signal: signal ? AbortSignal.any([signal, timeout]) : timeout
    }, response => {
      if (!limit && response.statusCode === 204) {
        response.destroy();
        return resolve(null);
      }
      if (!limit || response.statusCode !== 200) {
        response.destroy();
        return reject(new Error("Studio declined command"));
      }
      const chunks = [];
      let size = 0;
      response.on("error", reject);
      response.on("data", chunk => {
        size += chunk.length;
        if (size > limit) return response.destroy(new Error("Studio reply too large"));
        chunks.push(chunk);
      });
      response.on("end", () => resolve(Buffer.concat(chunks).toString()));
    });
    req.on("error", reject);
  });
}

export async function readState(signal) {
  const state = JSON.parse(await request("/native/state", 1024, signal));
  for (const slug of toggles) {
    if (typeof state?.[slug] !== "boolean") throw new Error("Invalid Studio state");
  }
  return state;
}

export async function readPreview(item, signal) {
  const path = "/native/preview?" + new URLSearchParams({ item });
  if (path.length > 4096) throw new Error("Scene name too long");
  const { image, live } = JSON.parse(await request(path, 160 * 1024, signal));
  const prefix = "data:image/png;base64,";
  if (typeof live !== "boolean" || typeof image !== "string" || !image.startsWith(prefix)) {
    throw new Error("Invalid scene preview");
  }
  const data = image.slice(prefix.length);
  const png = Buffer.from(data, "base64");
  if (
    png.length < 45 ||
    png.toString("base64") !== data ||
    png.toString("hex", 0, 16) !== "89504e470d0a1a0a0000000d49484452" ||
    png.readUInt32BE(16) !== 144 ||
    png.readUInt32BE(20) !== 144
  ) {
    throw new Error("Invalid scene image");
  }
  return { image, live };
}

export async function targets(action) {
  if (!targeted.has(action)) {
    await request("/native/ping");
    return [];
  }
  const list = JSON.parse(await request("/native/targets/" + action, 4 * 1024 * 1024));
  const isTarget = row =>
    Array.isArray(row) && row.length === 2 && row.every(value => typeof value === "string");
  if (!Array.isArray(list) || !list.every(isTarget)) {
    throw new Error("Invalid Studio reply");
  }
  return list;
}

export async function run(action, item) {
  let path = "/native/run/" + action;
  if (targeted.has(action)) {
    if (typeof item !== "string" || !item) return false;
    path += "?" + new URLSearchParams({ item });
  }
  if (path.length > 4096) return false;
  return await request(path) === null;
}
