const names = {
  scene: "Scene",
  playlist: "Playlist",
  cue: "Playlist cue",
  "test-alert": "Test alert",
  social: "Platform"
};
let send, entries = [], current = "", slug;

function draw() {
  drawChoices(entries, current, t("Choose…"), false);
  el("clear").hidden = !current;
  const assigned = entries.find(([id]) => id === current);
  if (!current) showStatus(t("Choose a target for this key."));
  else if (!assigned) showStatus(t("This target is missing from the current project."), true);
  else showStatus(t("Assigned {label}", assigned[1]));
}

el("filter").oninput = draw;
el("choice").onchange = () => send({ type: "select", item: el("choice").value });
el("clear").onclick = () => send({ type: "select", item: "" });
el("refresh").onclick = () => send?.({ type: "list" });
el("preview").onchange = () => send({ type: "preview", enabled: el("preview").checked });

function update(message) {
  if (message.type === "preview" && slug === "scene") {
    el("preview-label").hidden = false;
    el("preview").checked = message.enabled;
    return;
  }
  if (message.type === "state") {
    const football = slug === "football-toggle";
    const name = football ? t("Live football") : t("Live alerts");
    const state = message.enabled === null ? "Unavailable" : message.enabled ? "On" : "Off";
    const label = name + " (" + t(state) + ")";
    const toggle = el("toggle");
    if (toggle.textContent === label) return;
    toggle.hidden = false;
    toggle.textContent = label;
    toggle.dataset.state = state;
    if (message.enabled === null) return showStatus(t("Open Studio and enable Settings > Stream Deck."), true);
    if (football) return showStatus(message.enabled
      ? t("Press the key to turn live football off.") : t("Press the key to turn live football on."));
    return showStatus(message.enabled
      ? t("Press the key to turn live alerts off.") : t("Press the key to turn live alerts on."));
  }
  if (message.type === "offline") {
    el("picker").hidden = el("clear").hidden = true;
    return showStatus(t("Open Studio and enable Settings > Stream Deck, then refresh."), true);
  }
  if (message.type === "result") {
    const text = message.ok ? t("Accepted by Studio.") : t("Action unavailable. Check Studio and refresh.");
    return showStatus(text, !message.ok);
  }
  if (message.type !== "targets") return;
  if (!Object.hasOwn(names, slug)) return showStatus(t("Ready. Press the key to run this action in Studio."));
  el("picker").hidden = false;
  el("label").textContent = t(names[slug]);
  el("hint").textContent = slug === "cue" ? t("Follows the position in the playlist.")
    : slug === "social" ? t("Set the account and metric in Plugins > Social counters.") : "";
  entries = message.options;
  current = message.item;
  draw();
}

connectInspector(update, (sendMessage, action) => {
  send = sendMessage;
  slug = action.split(".").pop();
});
