// 仅桌面端注入。网页历史与关闭当前原生窗口是两种独立操作。
(function () {
  if (window !== window.top || window.__SZU_OFFICIAL_BROWSER__ || location.protocol === "about:")
    return;
  const host = document.createElement("div");
  window.__SZU_OFFICIAL_BROWSER__ = host;
  host.id = "szu-official-browser";
  host.style.cssText =
    "all:initial!important;position:fixed!important;top:8px!important;left:50%!important;transform:translateX(-50%)!important;z-index:2147483647!important;max-width:calc(100vw - 16px)!important";
  const root = host.attachShadow({ mode: "open" });
  const style = document.createElement("style");
  style.textContent = `
    :host([data-embedded]) {position:static!important; transform:none!important; display:block!important}
    nav {color-scheme:light dark; display:flex; align-items:center; gap:2px; padding:4px;
      max-width:calc(100vw - 26px); border:1px solid color-mix(in srgb, CanvasText 16%, transparent);
      background:Canvas; color:CanvasText; border-radius:24px; box-shadow:0 2px 12px #0003;
      font:13px/1.3 system-ui,sans-serif}
    button {display:grid; place-items:center; cursor:pointer; width:36px; height:36px; flex:none;
      border:0; border-radius:50%; background:transparent; color:inherit}
    button:hover,button:focus-visible {background:color-mix(in srgb, CanvasText 10%, Canvas)}
    button:disabled {opacity:.35; cursor:default}
    button:first-child {background:Highlight;color:HighlightText}
    section {display:grid; min-width:0; width:clamp(100px,24vw,340px); padding:0 10px}
    span,small {white-space:nowrap; text-overflow:ellipsis; overflow:hidden}
    small {opacity:.72}
    nav.compact > :not(:last-child) {display:none}
    nav.compact svg {transform:rotate(180deg)}
    @media(max-width:400px){section{display:none}}
  `;
  const nav = document.createElement("nav");
  nav.setAttribute("aria-label", "网页工具栏");
  root.append(style, nav);

  function button(label, path, action) {
    const control = document.createElement("button");
    control.type = "button";
    control.title = label;
    control.setAttribute("aria-label", label);
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("width", "20");
    svg.setAttribute("height", "20");
    svg.setAttribute("viewBox", "0 0 24 24");
    const line = document.createElementNS(svg.namespaceURI, "path");
    line.setAttribute("d", path);
    line.setAttribute("fill", "none");
    line.setAttribute("stroke", "currentColor");
    line.setAttribute("stroke-width", "2");
    line.setAttribute("stroke-linecap", "round");
    line.setAttribute("stroke-linejoin", "round");
    svg.append(line);
    control.append(svg);
    control.addEventListener("click", action);
    nav.append(control);
    return control;
  }
  button("返回应用", "M6 6L18 18M6 18L18 6", () =>
    location.replace("https://szu-return.invalid/close"),
  );
  const back = button("网页后退", "M20 12H4M11 5L4 12L11 19", () => history.back());
  const forward = button("网页前进", "M4 12H20M13 5L20 12L13 19", () => history.forward());
  button("刷新页面", "M20 4V10H14M20 10A8 8 0 1 0 19 16", () => location.reload());
  const info = document.createElement("section");
  const title = document.createElement("span");
  const domain = document.createElement("small");
  domain.textContent = location.host;
  info.append(title, domain);
  nav.append(info);
  const collapse = button("收起工具栏", "M6 15L12 9L18 15", () => {
    const folded = nav.classList.toggle("compact");
    collapse.title = folded ? "展开工具栏" : "收起工具栏";
    collapse.setAttribute("aria-label", collapse.title);
  });

  function sync() {
    if (!host.isConnected && document.body) document.body.append(host);
    const name = document.title || location.host;
    if (title.textContent !== name) title.textContent = name;
    back.disabled = !(window.navigation?.canGoBack ?? history.length > 1);
    forward.disabled = !(window.navigation?.canGoForward ?? history.length > 1);
  }
  sync();
  document.addEventListener("DOMContentLoaded", sync, { once: true });
  setInterval(sync, 500);
})();
