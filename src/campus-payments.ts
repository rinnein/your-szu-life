export const WECHAT_SERVICES = [
  {
    id: "electricity",
    title: "电费",
    description: "前往官方微信服务办理宿舍电费。",
    url: "https://weixiao.qq.com/apps/public/service/index.html?hid=bf11210a3cc169eaa981beeb476596f6&media_id=gh_a280c83dc0be",
  },
  {
    id: "campus-card",
    title: "校园卡",
    description: "前往官方微信服务充值或查询校园卡。",
    url: "https://ecardwx.szu.edu.cn/wechat/home/index.html",
  },
] as const;

export const CAMPUS_PAYMENTS_LAST_ROUTE_KEY = "your-szu-life.campus-payments.last-route";

export const ELECTRICITY_TABS = [
  { path: "/life/campus-payments/electricity", label: "查电量" },
  { path: "/life/campus-payments/recharge", label: "充电费" },
] as const;

// 旧版聚合入口仍可恢复上次访问的服务，生活页直接链接到各自的页面。
export const CAMPUS_PAYMENTS_ROUTES: readonly string[] = [
  "/life/campus-payments/card",
  "/life/campus-payments/network",
  ...ELECTRICITY_TABS.map((tab) => tab.path),
];

export function readLastCampusPaymentsRoute() {
  try {
    return globalThis.localStorage?.getItem(CAMPUS_PAYMENTS_LAST_ROUTE_KEY) ?? null;
  } catch {
    return null;
  }
}

export function saveLastCampusPaymentsRoute(pathname: string) {
  try {
    globalThis.localStorage?.setItem(CAMPUS_PAYMENTS_LAST_ROUTE_KEY, pathname);
  } catch {
    // Storage can be unavailable in private or native WebView contexts.
  }
}

export type NetworkFeePortalNotice = {
  code:
    | "loadTimeout"
    | "loginTimeout"
    | "formTimeout"
    | "navigationFailed"
    | "credentialsUnavailable";
  message: string;
};
