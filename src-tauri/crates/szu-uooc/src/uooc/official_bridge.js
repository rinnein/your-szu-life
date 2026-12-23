// 注入到独立 UOOC 官方网页窗口的返回按钮。
// Android 上官网 history 可能很深，系统返回键要退很多次；固定返回按钮直接关闭窗口。
(function () {
  if (window.__SZU_UOOC_OFFICIAL_BACK__) return;
  window.__SZU_UOOC_OFFICIAL_BACK__ = true;

  function mount() {
    if (document.getElementById("szu-uooc-official-back")) return;
    var btn = document.createElement("button");
    btn.id = "szu-uooc-official-back";
    btn.type = "button";
    btn.setAttribute("data-webview-navigation", "back");
    btn.setAttribute("aria-label", "返回应用");
    btn.textContent = "← 返回";
    btn.style.cssText = [
      "position:fixed",
      "top:12px",
      "left:12px",
      "z-index:2147483647",
      "padding:8px 14px",
      "border:0",
      "border-radius:20px",
      "background:#6750a4",
      "color:#fff",
      "font-size:14px",
      "line-height:20px",
      "box-shadow:0 2px 8px rgba(0,0,0,.22)",
      "cursor:pointer",
    ].join(";");
    btn.addEventListener("click", function () {
      try {
        window.close();
      } catch (e) {}
      try {
        if (window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.getCurrentWebviewWindow) {
          window.__TAURI__.core.getCurrentWebviewWindow().then(function (w) {
            return w.close();
          }).catch(function () {});
        }
      } catch (e) {}
    });
    (document.body || document.documentElement).appendChild(btn);
    // 外部 SPA 可能替换 body，定时确保按钮仍挂载。
    setInterval(mount, 1000);
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", mount, { once: true });
  } else {
    mount();
  }
})();
