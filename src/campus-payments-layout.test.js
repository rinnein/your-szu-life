/** @vitest-environment node */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vite-plus/test";

const styles = readFileSync(import.meta.dirname + "/index.css", "utf8");

// 微信服务的布局契约：充值页与校园卡页各自只渲染一块 WeChatServiceCard，
// 卡内竖向排布，操作按钮在宽屏靠左、窄屏拉满。
// （旧的两列 `.payments-wechat-grid` 网格随旧版页面一起消失。）
describe("campus payments responsive layout contract", () => {
  it("stacks the WeChat service content vertically", () => {
    expect(styles).toMatch(/\.payments-wechat-content\s*\{[^}]*flex-direction: column/);
  });
  it("keeps the action button left-aligned on wide screens", () => {
    expect(styles).toMatch(/\.payments-wechat-content > button\s*\{\s*align-self: flex-start/);
  });
  it("stretches the action button on narrow screens", () => {
    expect(styles).toMatch(
      /@media \(max-width: 700px\)[\s\S]*\.payments-wechat-content > button\s*\{\s*align-self: stretch/,
    );
  });
});

describe("material component narrow screen layout contract", () => {
  it("strips automatic minimum inline size from material custom elements", () => {
    expect(styles).toMatch(/m-tabs,\s*m-text-field,\s*m-select,\s*m-datepicker/);
    expect(styles).toMatch(/m-tabs,[\s\S]*?min-inline-size:\s*0/);
    expect(styles).toMatch(/m-card\s*\{[^}]*min-inline-size:\s*0/);
  });

  it("permits text wrapping on card headlines and subheads", () => {
    expect(styles).toMatch(
      /m-card\s+\[slot="subhead"\],\s*m-card\s+\[slot="headline"\]\s*\{[^}]*white-space:\s*normal/,
    );
  });

  it("permits top app bar actions to wrap without pushing off-screen", () => {
    expect(styles).toMatch(/m-top-app-bar::part\(top-app-bar\)[\s\S]*?flex-wrap:\s*wrap/);
    expect(styles).toMatch(/m-top-app-bar::part\(headline\)[\s\S]*?min-inline-size:\s*0/);
    expect(styles).toMatch(/m-top-app-bar::part\(trailing\)[\s\S]*?min-inline-size:\s*0/);
  });

  it("ensures banners, disclosures, and data tables can shrink within grid tracks", () => {
    expect(styles).toMatch(/\.banner\s*\{[^}]*min-inline-size:\s*0/);
    expect(styles).toMatch(/\.disclosure\s*\{[^}]*min-inline-size:\s*0/);
    expect(styles).toMatch(/\.data-table-scroll\s*\{[^}]*min-inline-size:\s*0/);
  });

  it("prevents viewport horizontal overflow via clip on root documents", () => {
    expect(styles).toMatch(/html\s*\{[^}]*overflow-x:\s*clip/);
    expect(styles).toMatch(/body\s*\{[^}]*overflow-x:\s*clip/);
  });

  it("constrains announcement nav button shadow DOM internals to host bounds", () => {
    expect(styles).toMatch(/\.announcement-nav-btn\s*\{[^}]*overflow:\s*hidden/);
    expect(styles).toMatch(
      /\.announcement-nav-btn::part\(button\)[\s\S]*?min-width:\s*0\s*!important/,
    );
  });
});

describe("adaptive tabs narrow screen layout contract", () => {
  // 窄档触发器里的「标签：当前项」是 nowrap，内容宽度会作为 min-content 贡献
  // 传给祖先的隐式 auto 栅格列，把整页撑宽；min-width: 0 对此无效，只能靠
  // inline-size 容器化切断内容对自身横向尺寸的影响。
  it("keeps both adaptive modes from inflating ancestor grid tracks", () => {
    expect(styles).toMatch(/\.adaptive-tabs-strip-container\s*\{[^}]*contain:\s*inline-size/);
    expect(styles).toMatch(/\.adaptive-tabs-container\s*\{[^}]*contain:\s*inline-size/);
  });

  it("gives the campus network page a shrinkable single column", () => {
    expect(styles).toMatch(
      /\.campus-network-layout\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\)/,
    );
  });
});
