// @vitest-environment jsdom
import { runInNewContext } from "node:vm";
import { expect, it, vi } from "vite-plus/test";
import bridge from "../src-tauri/crates/szu-core/src/official_bridge.js?raw";

function setup(host = "www.uooc.net.cn", protocol = "https:") {
  const page = document;
  page.body.replaceChildren();
  page.title = "课程首页";
  const location = {
    protocol,
    host,
    replace: vi.fn(),
    reload: vi.fn(),
  };
  const history = { back: vi.fn(), forward: vi.fn(), length: 2 };
  const navigation = { canGoBack: true, canGoForward: false };
  const frame = { location, history, navigation };
  const interval = vi.fn();
  const context = {
    window: Object.assign(frame, { top: frame }),
    document: page,
    location,
    history,
    setInterval: interval,
  };
  runInNewContext(bridge, context);
  const root = page.querySelector("#szu-official-browser")!.shadowRoot!;
  const button = (name: string) => root.querySelector<HTMLButtonElement>(`[aria-label="${name}"]`)!;
  const update = () => interval.mock.calls[0][0]();
  return { root, page, button, update, location, history, navigation };
}

it("separates website history and reload from dismissing the native window", () => {
  const { root, page, button, update, location, history, navigation } = setup();
  expect(root.querySelector("small")?.textContent).toBe("www.uooc.net.cn");
  button("网页后退").click();
  expect(history.back).toHaveBeenCalledOnce();
  expect(button("网页前进").disabled).toBe(true);
  navigation.canGoForward = true;
  page.title = "期末考试";
  update();
  expect(root.querySelector("span")?.textContent).toBe("期末考试");
  button("网页前进").click();
  expect(history.forward).toHaveBeenCalledOnce();
  button("刷新页面").click();
  expect(location.reload).toHaveBeenCalledOnce();
  expect(location.replace).not.toHaveBeenCalled();
  button("返回应用").click();
  expect(location.replace).toHaveBeenCalledWith("https://szu-return.invalid/close");
});

it("restores a collapsed toolbar after a SPA body replacement", () => {
  const { root, page, button, update } = setup();
  button("收起工具栏").click();
  page.body.replaceChildren();
  update();
  expect(root.host.isConnected).toBe(true);
  expect(root.querySelector("nav")?.classList.contains("compact")).toBe(true);
  button("展开工具栏").click();
  expect(root.querySelector("nav")?.classList.contains("compact")).toBe(false);
});

it.each([
  ["bkxk.szu.edu.cn", "http:"],
  ["bkxk.webvpn.szu.edu.cn", "https:"],
])("shows the enrollment host %s without a UOOC fallback", (host, protocol) => {
  const { page, root, update, button, location } = setup(host, protocol);
  page.title = "";
  update();
  expect(root.querySelector("small")?.textContent).toBe(host);
  expect(root.querySelector("span")?.textContent).toBe(host);
  button("返回应用").click();
  expect(location.replace).toHaveBeenCalledWith("https://szu-return.invalid/close");
});
