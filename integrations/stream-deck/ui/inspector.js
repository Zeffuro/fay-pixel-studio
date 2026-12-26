let send, entries = [], current, confirming = false;

function redraw() {
  el("library").hidden = !entries.length;
  drawChoices(entries, current, t("Select a button"), true);
  el("forget").disabled = !el("choice").value;
  el("clear").disabled = !current;
  el("forget").textContent = t("Forget button");
  confirming = false;
}

function update({ buttons, ref, status: result }) {
  entries = buttons.map(({ id, label }) => [id, buttonLabel(label)]);
  current = ref;
  redraw();
  const label = entries.find(([id]) => id === ref)?.[1];
  const errors = {
    invalid: t("Paste a valid Studio button URL."),
    full: t("Forget an unused button first."),
    failed: t("Check Studio is running and the button URL is still valid.")
  };
  if (Object.hasOwn(errors, result)) return showStatus(errors[result], true);
  if (result === "removed") return showStatus(t("Forgot this button on this computer."));
  if (ref && !label) return showStatus(t("Button unavailable here. Assign a new URL."), true);
  if (!label) return showStatus(t("No button assigned."));
  showStatus(result === "queued" ? t("Queued {label}", label) : t("Assigned {label}", label));
}

el("filter").oninput = redraw;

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
  showStatus(t("All keys using this button will stop working. This does not revoke the URL in Studio."), true);
};
el("add").onsubmit = event => {
  event.preventDefault();
  if (!send) return;
  const url = el("url").value.trim();
  el("url").value = "";
  el("filter").value = "";
  assign({ type: "add", url });
};

connectInspector(update, sendMessage => {
  send = sendMessage;
  el("save").disabled = false;
});
