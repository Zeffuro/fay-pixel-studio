const el = id => document.getElementById(id);

function showStatus(message, error = false) {
  el("status").textContent = message;
  el("status").classList.toggle("error", error);
}

function drawChoices(entries, current, placeholder, allowEmpty) {
  const query = el("filter").value.trim().toLowerCase();
  const matches = entries.filter(([, label]) => label.toLowerCase().includes(query));
  const select = el("choice");
  select.replaceChildren(new Option(matches.length ? placeholder : t("No matches"), ""));
  select.options[0].disabled = !allowEmpty;
  for (const [id, label] of matches) select.add(new Option(label, id));
  select.value = matches.some(([id]) => id === current) ? current : "";
  select.title = select.selectedOptions[0]?.text ?? "";
  select.disabled = el("prev").disabled = el("next").disabled = !matches.length;
}

function step(direction) {
  const select = el("choice");
  const count = select.length - 1;
  if (!count) return;
  const index = select.selectedIndex || (direction > 0 ? 0 : 1);
  select.selectedIndex = 1 + (index - 1 + direction + count) % count;
  select.onchange();
}

el("prev").onclick = () => step(-1);
el("next").onclick = () => step(1);

function connectInspector(update, ready) {
  window.connectElgatoStreamDeckSocket = (port, context, registerEvent, info, actionInfo) => {
    localize(info);
    const { action } = JSON.parse(actionInfo);
    const socket = new WebSocket("ws://127.0.0.1:" + Number(port));
    socket.onopen = () => {
      socket.send(JSON.stringify({ event: registerEvent, uuid: context }));
      const send = payload => socket.send(JSON.stringify({
        event: "sendToPlugin", action, context, payload
      }));
      ready(send, action);
      send({ type: "list" });
    };
    socket.onmessage = event => {
      const message = JSON.parse(event.data);
      if (message.event === "sendToPropertyInspector") update(message.payload);
    };
    socket.onclose = () => {
      const toggle = el("toggle");
      if (toggle) toggle.hidden = true;
      document.querySelectorAll("input,button,select").forEach(field => field.disabled = true);
      showStatus(t("Disconnected. Select this key again."), true);
    };
  };
}
