const el = id => document.getElementById(id);
let send, entries = [], current, confirming = false;

function redraw() {
  const query = el("filter").value.trim().toLowerCase();
  const matches = entries.filter(entry => entry.label.toLowerCase().includes(query));
  el("library").hidden = !entries.length;
  const select = el("choice");
  select.replaceChildren(new Option(matches.length ? t("Select a button") : t("No matches"), ""));
  for (const { id, label } of matches) select.add(new Option(label, id));
  select.value = matches.some(entry => entry.id === current) ? current : "";
  select.title = select.selectedOptions[0].text;
  el("prev").disabled = el("next").disabled = select.disabled = !matches.length;
  el("forget").disabled = !select.value;
  el("clear").disabled = !current;
  el("forget").textContent = t("Forget button");
  confirming = false;
}

function status(message, error = false) {
  el("status").textContent = message;
  el("status").classList.toggle("error", error);
}

function update({ buttons, ref, status: result }) {
  entries = buttons.map(({ id, label }) => ({ id, label: buttonLabel(label) }));
  current = ref;
  redraw();
  const label = entries.find(entry => entry.id === ref)?.label;
  const errors = {
    invalid: t("Paste a valid Studio button URL."),
    full: t("Forget an unused button first."),
    failed: t("Check Studio is running and the button URL is still valid.")
  };
  if (Object.hasOwn(errors, result)) return status(errors[result], true);
  if (result === "removed") return status(t("Forgot this button on this computer."));
  if (ref && !label) return status(t("Button unavailable here. Assign a new URL."), true);
  if (!label) return status(t("No button assigned."));
  status(result === "queued" ? t("Queued {label}", label) : t("Assigned {label}", label));
}

function step(direction) {
  const select = el("choice");
  const count = select.length - 1;
  if (!count) return;
  const index = select.selectedIndex || (direction > 0 ? 0 : 1);
  select.selectedIndex = 1 + (index - 1 + direction + count) % count;
  select.onchange();
}

el("filter").oninput = redraw;
el("prev").onclick = () => step(-1);
el("next").onclick = () => step(1);
function assign(payload) {
  confirming = false;
  el("forget").textContent = t("Forget button");
  el("forget").disabled = true;
  send(payload);
}
el("choice").onchange = () => assign({ type: "select", ref: el("choice").value });
el("clear").onclick = () => assign({ type: "select", ref: "" });
el("forget").onclick = () => {
  if (!current || current !== el("choice").value) return;
  if (confirming) return assign({ type: "forget", ref: current });
  confirming = true;
  el("forget").textContent = t("Confirm removal");
  status(t("All keys using this button will stop working. This does not revoke the URL in Studio."), true);
};
el("add").onsubmit = event => {
  event.preventDefault();
  if (!send) return;
  const url = el("url").value.trim();
  el("url").value = "";
  el("filter").value = "";
  assign({ type: "add", url });
};

window.connectElgatoStreamDeckSocket = (port, context, registerEvent, info, actionInfo) => {
  localize(info);
  const { action } = JSON.parse(actionInfo);
  const socket = new WebSocket("ws://127.0.0.1:" + Number(port));
  socket.onopen = () => {
    socket.send(JSON.stringify({ event: registerEvent, uuid: context }));
    send = payload => socket.send(JSON.stringify({ event: "sendToPlugin", action, context, payload }));
    el("save").disabled = false;
    send({ type: "list" });
  };
  socket.onmessage = event => {
    const message = JSON.parse(event.data);
    if (message.event === "sendToPropertyInspector") update(message.payload);
  };
  socket.onclose = () => {
    document.querySelectorAll("input,button,select").forEach(field => field.disabled = true);
    status(t("Disconnected. Select this key again."), true);
  };
};
