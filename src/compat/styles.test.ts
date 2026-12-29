// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vite-plus/test";
import { installStyleCompatibility, synchronizeHas } from "./styles";
import { SHEET_METADATA, type HasRule } from "./contracts";

afterEach(() => {
  document.body.innerHTML = "";
});
describe("scoped :has fallback", () => {
  it("retains a shared condition on every candidate, including document ancestors", () => {
    document.body.innerHTML = '<div class="app-frame"><main data-fullscreen></main></div>';
    const rules = [":root", "body", ".app-frame"].map((candidate) => ({
      attribute: "data-szu-has-fullscreen",
      candidate,
      conditions: ["[data-fullscreen]"],
    }));
    synchronizeHas(document, rules);
    for (const selector of [":root", "body", ".app-frame"])
      expect(document.querySelector(selector)!.hasAttribute("data-szu-has-fullscreen")).toBe(true);
    document.querySelector("main")!.removeAttribute("data-fullscreen");
    synchronizeHas(document, rules);
    expect(document.querySelectorAll("[data-szu-has-fullscreen]")).toHaveLength(0);
  });
  it("handles children, siblings, negation and state removal", () => {
    document.body.innerHTML =
      '<div class="control"><input disabled><span class="label"></span></div><p></p>';
    const rules: HasRule[] = [
      {
        attribute: "data-szu-has-disabled",
        candidate: ".control",
        conditions: ["> input:disabled"],
      },
      { attribute: "data-szu-has-next", candidate: ".control", conditions: ["+ p"] },
    ];
    synchronizeHas(document, rules);
    const control = document.querySelector(".control")!;
    expect(control.hasAttribute("data-szu-has-disabled")).toBe(true);
    expect(control.hasAttribute("data-szu-has-next")).toBe(true);
    document.querySelector("input")!.disabled = false;
    document.querySelector("p")!.remove();
    synchronizeHas(document, rules);
    expect(control.hasAttribute("data-szu-has-disabled")).toBe(false);
    expect(control.hasAttribute("data-szu-has-next")).toBe(false);
  });
  it("never crosses a shadow boundary and disconnects removed roots", () => {
    const controller = installStyleCompatibility(document, {
      has: true,
      colorMix: false,
      containers: false,
      viewport: false,
    });
    try {
      const host = document.createElement("div");
      document.body.append(host);
      const root = host.attachShadow({ mode: "open" });
      root.innerHTML = '<div class="control"><span class="label"></span></div>';
      const rules = [
        { attribute: "data-szu-has-label", candidate: ".control", conditions: [".label"] },
      ];
      synchronizeHas(document, rules);
      expect(root.querySelector(".control")!.hasAttribute("data-szu-has-label")).toBe(false);
      synchronizeHas(root, rules);
      expect(root.querySelector(".control")!.hasAttribute("data-szu-has-label")).toBe(true);
      controller.flush();
      expect(controller.rootCount()).toBe(2);
      host.remove();
      controller.flush();
      expect(controller.rootCount()).toBe(1);
    } finally {
      controller.dispose();
    }
  });
});

it("matches container ranges at exact and fractional breakpoints", () => {
  const marker = btoa(
    JSON.stringify({
      owners: [{ selector: ".paper", name: "paper" }],
      containers: [
        { name: "paper", attribute: "data-medium", min: 600, max: 840, maxExclusive: true },
        { name: "paper", attribute: "data-small", max: 600 },
        { name: "paper", attribute: "data-large", min: 840, minExclusive: true },
      ],
    }),
  );
  document.body.innerHTML = `<style>:root { ${SHEET_METADATA}: "${marker}" }</style>`;
  const papers = [600, 839.5, 840, 841].map((width) => {
    const paper = document.createElement("div");
    paper.className = "paper";
    paper.getBoundingClientRect = () => new DOMRect(0, 0, width, 100);
    document.body.append(paper);
    return paper;
  });
  const controller = installStyleCompatibility(document, {
    has: false,
    colorMix: false,
    containers: true,
    viewport: false,
  });
  try {
    controller.flush();
    expect(papers.map((p) => p.hasAttribute("data-medium"))).toEqual([true, true, false, false]);
    expect(papers.map((p) => p.hasAttribute("data-small"))).toEqual([true, false, false, false]);
    expect(papers.map((p) => p.hasAttribute("data-large"))).toEqual([false, false, false, true]);
  } finally {
    controller.dispose();
  }
});
