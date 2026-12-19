import { get } from "node:http";

export const origin = "http://127.0.0.1:18714";
export const labels = {
  "program-start": "Play", "program-stop": "Stop", playlist: "Playlist",
  "rotation-start": "Rotate", "schedule-stop": "End",
  scene: "Scene", cue: "Cue", pause: "Pause", resume: "Resume", next: "Next",
  "previous-scene": "Prev scene", "next-scene": "Next scene",
  formations: "Formation", lineups: "Lineups", "twitch-chat": "Chat", social: "Counter",
  weather: "Weather", "weather-refresh": "Refresh",
  "resume-program": "Return", black: "Clear", connect: "Connect", disconnect: "Unlink",
  "football-toggle": "Football", scoreboard: "Score", "repeat-goal": "Replay",
  eq: "EQ", "eq-stop": "Stop EQ", "alerts-toggle": "Alerts", "test-alert": "Test",
  clock: "Clock", date: "Date", lamp: "Lamp", alarm: "Alarm",
  "brightness-up": "Brighter", "brightness-down": "Dimmer", warmer: "Warmer", cooler: "Cooler",
  "skip-alert": "Skip", "show-app": "Studio"
};
export const toggles = new Set(["football-toggle", "alerts-toggle"]);

export function parseButton(url) {
  if (typeof url !== "string" || !url.startsWith(origin)) return null;
  const path = url.slice(origin.length);
  if (path.length > 4096 || /[^!-~]/.test(path)) return null;
  const parts = /^\/action\/[a-zA-Z0-9_-]{36}\/([a-z-]+)(?:\?item=((?:[\w.*+\-]|%[a-fA-F0-9]{2})+))?$/.exec(path);
  if (!parts || !Object.hasOwn(labels, parts[1])) return null;
  const [, action, item] = parts;
  if (["scene", "cue", "playlist", "test-alert", "social"].includes(action) !== Boolean(item)) return null;
  const target = new URLSearchParams(item ? "item=" + item : "").get("item");
  const name = labels[action];
  return { path, name, label: target ? name + " / " + target : name };
}

// Preserve the exact request target hashed by Studio. No proxies, redirects or retries.
export function dispatch(url, request = get) {
  const button = parseButton(url);
  if (!button) return Promise.resolve(false);
  return new Promise(resolve => {
    const req = request({
      hostname: "127.0.0.1", port: 18714, path: button.path, agent: false,
      signal: AbortSignal.timeout(1500)
    }, response => {
      resolve(response.statusCode === 204);
      response.destroy();
    });
    req.on("error", () => resolve(false));
  });
}
