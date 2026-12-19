const el = id => document.getElementById(id);
const names = {
  scene: "Scene",
  playlist: "Playlist",
  cue: "Playlist cue",
  "test-alert": "Test alert",
  social: "Platform"
};
let send, entries = [], current = "", slug;

function status(text, error = false) {
  el("status").textContent = text;
  el("status").classList.toggle("error", error);
}

function draw() {
  const query = el("filter").value.trim().toLowerCase();
  const matches = entries.filter(([, label]) => label.toLowerCase().includes(query));
  const select = el("choice");
  select.replaceChildren(new Option(matches.length ? t("Choose…") : t("No matches"), ""));
  select.options[0].disabled = true;
  for (const [id, label] of matches) select.add(new Option(label, id));
  select.value = matches.some(([id]) => current === id) ? current : "";
  select.title = select.selectedOptions[0]?.text ?? "";
  select.disabled = el("prev").disabled = el("next").disabled = !matches.length;
  el("clear").hidden = !current;
  const assigned = entries.find(([id]) => id === current);
  if (!current) status(t("Choose a target for this key."));
  else if (!assigned) status(t("This target is missing from the current project."), true);
  else status(t("Assigned {label}", assigned[1]));
}

function step(direction) {
  const select = el("choice");
  const count = select.length - 1;
  if (!count) return;
  const i = select.selectedIndex || (direction > 0 ? 0 : 1);
  select.selectedIndex = 1 + (i - 1 + direction + count) % count;
  select.onchange();
}

el("filter").oninput = draw;
el("prev").onclick = () => step(-1);
el("next").onclick = () => step(1);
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
    if (message.enabled === null) return status(t("Open Studio and enable Settings > Stream Deck."), true);
    if (football) return status(message.enabled
      ? t("Press the key to turn live football off.") : t("Press the key to turn live football on."));
    return status(message.enabled
      ? t("Press the key to turn live alerts off.") : t("Press the key to turn live alerts on."));
  }
  if (message.type === "offline") {
    el("picker").hidden = el("clear").hidden = true;
    return status(t("Open Studio and enable Settings > Stream Deck, then refresh."), true);
  }
  if (message.type === "result") {
    return status(message.ok ? t("Accepted by Studio.") : t("Action unavailable. Check Studio and refresh."), !message.ok);
  }
  if (message.type !== "targets") return;
  if (!Object.hasOwn(names, slug)) return status(t("Ready. Press the key to run this action in Studio."));
  el("picker").hidden = false;
  el("label").textContent = t(names[slug]);
  el("hint").textContent = slug === "cue" ? t("Follows the position in the playlist.")
    : slug === "social" ? t("Set the account and metric in Plugins > Social counters.") : "";
  entries = message.options;
  current = message.item;
  draw();
}

window.connectElgatoStreamDeckSocket = (port, context, registerEvent, info, actionInfo) => {
  localize(info);
  const { action } = JSON.parse(actionInfo);
  slug = action.split(".").pop();
  const socket = new WebSocket("ws://127.0.0.1:" + Number(port));
  socket.onopen = () => {
    socket.send(JSON.stringify({ event: registerEvent, uuid: context }));
    send = payload => socket.send(JSON.stringify({ event: "sendToPlugin", action, context, payload }));
    send({ type: "list" });
  };
  socket.onmessage = event => {
    const message = JSON.parse(event.data);
    if (message.event === "sendToPropertyInspector") update(message.payload);
  };
  socket.onclose = () => {
    el("toggle").hidden = true;
    document.querySelectorAll("input,button,select").forEach(field => field.disabled = true);
    status(t("Disconnected. Select this key again."), true);
  };
};
