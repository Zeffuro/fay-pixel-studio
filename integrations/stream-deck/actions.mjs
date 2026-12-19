import { toggles } from "./src/buttons.mjs";

const mint = "#58e2ca";
const amber = "#ffb965";
const red = "#ff747b";
const white = "#ffffff";
const sceneFrame = "M6 3H4Q2 3 2 5v10q0 2 2 2h2M14 3h2q2 0 2 2v10q0 2-2 2h-2";
const sun = "M7 6a4 4 0 1 0 0 8 4 4 0 1 0 0-8ZM7 2v1M7 17v1M2 5l.8.8M2 15l.8-.8M12 5l-.8.8M12 15l-.8-.8";
const thermometer = "M5 11V4a2 2 0 0 1 4 0v7a4 4 0 1 1-4 0ZM7 13v2";

const actions = [
  {
    slug: "program-start", name: "Start Current Playlist", title: "Start",
    tooltip: "Start the playlist selected in Studio.",
    line: "M5 3v14", accent: "M9 4l9 6-9 6Z"
  },
  {
    slug: "program-stop", name: "Stop Playback", title: "Stop",
    tooltip: "Stop playback and cancel any pending connection.",
    line: "M5 3h10q2 0 2 2v10q0 2-2 2H5q-2 0-2-2V5q0-2 2-2Z",
    color: red
  },
  {
    slug: "rotation-start", name: "Start Rotation", title: "Rotate",
    tooltip: "Play the scenes and playlists in the Schedule rotation.",
    line: "M5 5a8 8 0 0 1 13 5M15 15A8 8 0 0 1 2 10M5 2v3h3M15 18v-3h-3",
    accent: "M8 7l5 3-5 3Z"
  },
  {
    slug: "schedule-stop", name: "Stop Schedule", title: "End",
    tooltip: "Stop the rotation and disable timed inserts, automatic match coverage and startup rotation.",
    line: "M2 7h16M6 2v3M14 2v3M2 4h16v14H2Z",
    accent: "M8 10h4v5H8Z", color: red
  },
  {
    slug: "playlist", name: "Play Playlist", title: "Playlist",
    tooltip: "Play a specific playlist by name.",
    line: "M2 4h16M2 10h6M2 16h6", accent: "M12 9l6 4-6 4Z"
  },
  {
    slug: "scene", name: "Show Scene", title: "Scene",
    tooltip: "Show a specific scene from the current project.",
    line: "M4 3h12q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V5q0-2 2-2ZM2 14l5-5 5 5 3-3 3 3",
    accent: "M12 7a1 1 0 1 0 2 0 1 1 0 1 0-2 0"
  },
  {
    slug: "previous-scene", name: "Previous Scene", title: "Prev scene",
    tooltip: "Show the previous scene in the project.",
    line: sceneFrame, accent: "M12 5l-5 5 5 5"
  },
  {
    slug: "next-scene", name: "Next Scene", title: "Next scene",
    tooltip: "Show the next scene in the project.",
    line: sceneFrame, accent: "M8 5l5 5-5 5"
  },
  {
    slug: "cue", name: "Play One Cue", title: "Cue",
    tooltip: "Play one numbered cue from a playlist.",
    line: "M4 3v14M4 3h13l-3 4 3 4H4", accent: "M9 15h7"
  },
  {
    slug: "pause", name: "Pause Playback", title: "Pause",
    tooltip: "Pause the playing playlist.",
    line: "M5 4h2v12H5ZM13 4h2v12h-2Z", color: amber
  },
  {
    slug: "resume", name: "Resume Playback", title: "Resume",
    tooltip: "Continue the paused playlist from its current position.",
    line: "M5 3l12 7-12 7Z"
  },
  {
    slug: "next", name: "Next Cue", title: "Next",
    tooltip: "Advance to the next cue in the playing playlist.",
    line: "M3 4l9 6-9 6Z", accent: "M16 4v12"
  },
  {
    slug: "resume-program", name: "Return to Playlist", title: "Return",
    tooltip: "End a temporary display or restart the current playlist.",
    line: "M3 4h14M11 9h3a3.5 3.5 0 0 1 0 7H3",
    accent: "M6 13l-3 3 3 3"
  },
  {
    slug: "black", name: "Stop and Clear Output", title: "Clear",
    tooltip: "Stop playback and clear the display output.",
    line: "M4 4h12q2 0 2 2v8q0 2-2 2H4q-2 0-2-2V6q0-2 2-2Z",
    accent: "M3 18L17 2", accentColor: red
  },
  {
    slug: "connect", name: "Connect and Play", title: "Connect",
    tooltip: "Connect to the configured LED display and play the current playlist.",
    line: "M4 7h12v2a6 6 0 0 1-12 0ZM10 15v3", accent: "M7 2v5M13 2v5"
  },
  {
    slug: "disconnect", name: "Stop and Disconnect", title: "Unplug",
    tooltip: "Stop playback and disconnect the LED display.",
    line: "M4 11h12a6 6 0 0 1-12 0ZM10 17v1M7 2v4M13 2v4",
    accent: "M3 8.5h14", accentColor: red
  },
  {
    slug: "football-toggle", name: "Toggle Live Football", title: "Football",
    tooltip: "Turn live football updates on or off.",
    line: "M2 10a8 8 0 1 0 16 0 8 8 0 1 0-16 0M10 2v4M2.5 8l4 1M17.5 8l-4 1M8 13l-2 4M12 13l2 4",
    accent: "M10 6l3.5 3-1.5 4H8L6.5 9Z"
  },
  {
    slug: "scoreboard", name: "Show Live Scoreboard", title: "Score",
    tooltip: "Show the live football scoreboard during playback.",
    line: "M2 5h16v12H2ZM6 3v2M14 3v2M10 5v12",
    accent: "M5 9h1v4M13 9h2v4h-2Z"
  },
  {
    slug: "formations", name: "Show Formations", title: "Formation",
    tooltip: "Show both teams' formations for the selected match.",
    line: "M2 3h16v14H2ZM10 3v14",
    accent: "M5 10h.2M8 6h.2M8 14h.2M12 6h.2M12 14h.2M15 10h.2"
  },
  {
    slug: "lineups", name: "Show Starting Lineups", title: "Lineups",
    tooltip: "Show the starting players for both teams.",
    line: "M4 10H2V5l4-2 2 2h4l2-2 4 2v5h-2M5 8v9h10V8",
    accent: "M8 8h4l-3 6"
  },
  {
    slug: "repeat-goal", name: "Replay Last Goal", title: "Goal",
    tooltip: "Replay the most recent football goal alert.",
    line: "M3 8a7.5 7.5 0 1 1 0 5M2 3v5h5",
    accent: "M10.5 6.5l1.2 2.4 2.8.4-2 2 .5 2.7-2.5-1.3L8 14l.5-2.7-2-2 2.8-.4Z"
  },
  {
    slug: "eq", name: "Show Audio EQ", title: "EQ",
    tooltip: "Show the audio equalizer on the display.",
    line: "M2 10v6M6 6v10M10 3v13M14 9v7M18 12v4", accent: "M2 6h0M6 2h0M14 5h0M18 8h0"
  },
  {
    slug: "eq-stop", name: "Stop Audio EQ", title: "Stop EQ",
    tooltip: "End the standalone audio equalizer display.",
    line: "M2 9v7M6 4v12M10 7v9", accent: "M14 11h4v5h-4Z", accentColor: red
  },
  {
    slug: "clock", name: "Show Clock", title: "Clock",
    tooltip: "Show the current time on the display.",
    line: "M2 10a8 8 0 1 0 16 0 8 8 0 1 0-16 0", accent: "M10 5v5l4 2"
  },
  {
    slug: "date", name: "Show Date", title: "Date",
    tooltip: "Show today's date on the display.",
    line: "M3 4h14v14H3ZM3 8h14M6 2v3M14 2v3", accent: "M7 12l2 2 4-4"
  },
  {
    slug: "weather", name: "Show Weather", title: "Weather",
    tooltip: "Show current conditions for the location in Widgets.",
    line: "M5 17a3 3 0 0 1 0-6 5 5 0 0 1 9.5-.5A3.3 3.3 0 0 1 15 17Z",
    accent: "M11 5a4 4 0 0 1 6 4M14 1v1M18 3l1-1M9 2l1 1"
  },
  {
    slug: "weather-refresh", name: "Refresh Weather", title: "Refresh",
    tooltip: "Update current conditions without changing what's playing.",
    line: "M3 9a7 7 0 0 1 13-3M17 3v4h-4M17 11a7 7 0 0 1-13 3M3 17v-4h4",
    accent: "M8 10a2 2 0 1 1 4 0 2 2 0 1 1-4 0"
  },
  {
    slug: "alarm", name: "Show Alarm", title: "Alarm",
    tooltip: "Show flashing alarm lights on the display.",
    line: "M2 17h16M4 17l1-7a5 5 0 0 1 10 0l1 7ZM8 12l.5-2", color: red,
    accent: "M10 1v1M2 4l1 1M18 4l-1 1"
  },
  {
    slug: "lamp", name: "Show Lamp", title: "Lamp",
    tooltip: "Use the display as a lamp.",
    line: "M7 13C7 10 4 10 4 7a6 6 0 0 1 12 0c0 3-3 3-3 6ZM8 16h4M9 18h2",
    accent: "M8 7l2 2 2-2M10 9v4"
  },
  {
    slug: "brightness-up", name: "Increase Lamp Brightness", title: "Brighter",
    tooltip: "Make the lamp brighter and show it on the display.",
    line: sun, accent: "M13 10h5M15.5 7.5v5"
  },
  {
    slug: "brightness-down", name: "Decrease Lamp Brightness", title: "Dimmer",
    tooltip: "Dim the lamp and show it on the display.",
    line: sun, accent: "M13 10h5"
  },
  {
    slug: "warmer", name: "Warmer Lamp", title: "Warmer",
    tooltip: "Show the lamp with warmer white light.",
    line: thermometer, accent: "M15 14V5M12 8l3-3 3 3"
  },
  {
    slug: "cooler", name: "Cooler Lamp", title: "Cooler",
    tooltip: "Show the lamp with cooler white light.",
    line: thermometer, accent: "M15 5v9M12 11l3 3 3-3", accentColor: "#83cfff"
  },
  {
    slug: "alerts-toggle", name: "Toggle Live Alerts", title: "Alerts",
    tooltip: "Turn live stream alerts on the display on or off.",
    line: "M5 9a5 5 0 1 1 10 0q0 3 2 5H3q2-2 2-5ZM8 17q2 2 4 0M10 2v2",
    accent: "M2 7q0-3 2-4M18 7q0-3-2-4"
  },
  {
    slug: "social", name: "Show Social Counter", title: "Counter",
    tooltip: "Show the metric configured for a platform in Social counters.",
    line: "M3 17h14M4 14V9M9 14V6M14 14v-3",
    accent: "M3 6l6-4 4 5 5-4M14 3h4v4"
  },
  {
    slug: "twitch-chat", name: "Connect Public Twitch Chat", title: "Chat",
    tooltip: "Connect to the last public chat channel set in Stream Alerts.",
    line: "M2 3h16v11H9l-5 4v-4H2Z",
    accent: "M6 8h.1M10 8h.1M14 8h.1"
  },
  {
    slug: "test-alert", name: "Test Stream Alert", title: "Test",
    tooltip: "Send a sample alert for a chosen provider and event to the display.",
    line: "M4 3h12q2 0 2 2v8q0 2-2 2h-6l-5 3v-3H4q-2 0-2-2V5q0-2 2-2Z",
    accent: "M8 6l5 3-5 3Z"
  },
  {
    slug: "skip-alert", name: "Clear Stream Alerts", title: "Dismiss",
    tooltip: "Clear stream alerts from the output.",
    line: "M4 3h12q2 0 2 2v8q0 2-2 2h-6l-5 3v-3H4q-2 0-2-2V5q0-2 2-2Z",
    accent: "M8 7l4 4M12 7l-4 4", accentColor: red
  },
  {
    slug: "show-app", name: "Show Studio", title: "Studio",
    tooltip: "Bring the running Fay Pixel Studio window into view.",
    line: "M4 3h12q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V5q0-2 2-2ZM2 7h16",
    accent: "M7 14l6-4M9 10h4v4"
  }
];

export function namedActions(uuid) {
  return actions.map(({ slug, name, tooltip, title }) => ({
    UUID: uuid + "." + slug,
    Name: name,
    Tooltip: tooltip,
    Icon: "images/" + slug,
    Controllers: ["Keypad"],
    PropertyInspectorPath: "ui/native.html",
    SupportedInMultiActions: false,
    ...(toggles.has(slug) && { DisableAutomaticStates: true }),
    States: (toggles.has(slug) ? ["-key", "-on"] : ["-key"]).map(suffix => ({
      Image: "images/" + slug + suffix, TitleAlignment: "bottom", FontSize: 10, Title: title
    }))
  }));
}

const badges = {
  on: [mint, "M28 37h6v8h-6ZM38 45v-8l6 8v-8"],
  off: ["#bdc9dc", "M24 37h6v8h-6ZM34 45v-8h5M34 41h4M43 45v-8h5M43 41h4"],
  offline: [amber, "M22 45v-8l6 8v-8M32 46l6-10M42 45l3-8 3 8M43 43h4"]
};

function icon({ line, color = mint, accent, accentColor = amber }, key, status) {
  const size = key ? 72 : 20;
  const [ink, glyph] = badges[status] ?? [];
  const badge = status ? `
    <rect x="14" y="34" width="44" height="14" rx="4" fill="${ink}"/>
    <path stroke="#080d15" stroke-width="2" fill="none" stroke-linejoin="round" d="${glyph}"/>` : "";
  const frame = key ? `
    <rect width="72" height="72" fill="#101723"/>
    <rect x="7" y="5" width="58" height="44" rx="7" fill="#080d15" stroke="#475763"/>` : "";
  const transform = status ? ' transform="translate(22 5) scale(1.4)"'
    : key ? ' transform="translate(15 6) scale(2.1)"' : "";
  const detail = accent ? `<path stroke="${key ? accentColor : white}" d="${accent}"/>` : "";
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 ${size} ${size}">
  ${frame}${badge}
  <g${transform} fill="none" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
    <path stroke="${key ? color : white}" d="${line}"/>
    ${detail}
  </g>
</svg>`;
}

export function actionImages() {
  const images = {};
  for (const action of actions) {
    images[action.slug + ".svg"] = icon(action, false);
    const toggle = toggles.has(action.slug);
    images[action.slug + "-key.svg"] = icon(action, true, toggle ? "off" : undefined);
    if (toggle) {
      images[action.slug + "-on.svg"] = icon(action, true, "on");
      images[action.slug + "-offline.svg"] = icon(action, true, "offline");
    }
  }
  return images;
}
