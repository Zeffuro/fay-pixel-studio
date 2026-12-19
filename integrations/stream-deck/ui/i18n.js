let strings = {}, buttonNames = {};

function t(key, label) {
  const text = strings[key] ?? key;
  return label === undefined ? text : text.replace("{label}", () => label);
}

function buttonLabel(label) {
  const name = label.split(" / ", 1)[0];
  return (buttonNames[name] ?? name) + label.slice(name.length);
}

function localize(info) {
  const [base, variant] = (JSON.parse(info).application?.language ?? "").toLowerCase().split(/[-_]/);
  let language = base;
  if (base === "zh") {
    if (["cn", "hans"].includes(variant)) language = "zh_CN";
    if (["tw", "hant"].includes(variant)) language = "zh_TW";
  }
  if (!Object.hasOwn(catalogs, language)) return;
  strings = catalogs[language].Localization;
  buttonNames = catalogs[language].buttons;
  document.documentElement.lang = language.replace("_", "-");
  for (const element of document.querySelectorAll("[data-i18n]")) {
    element.textContent = t(element.textContent);
  }
  for (const attr of ["placeholder", "aria-label"]) {
    for (const element of document.querySelectorAll("[" + attr + "]")) {
      element.setAttribute(attr, t(element.getAttribute(attr)));
    }
  }
}
