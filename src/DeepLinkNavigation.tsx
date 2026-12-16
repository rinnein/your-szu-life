import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { setupDeepLinkListener } from "./deep-link";
import { isChildDocument, useLogicalNavigation } from "./logical-navigation";
import { pairLoginClientDial } from "./pair-login/api";
import { setPendingPairTarget } from "./pair-login/pending";
import { toast } from "./ui";
import { errorMessage } from "./async-state";

/** 与 Rust 侧 `desktop::TRAY_OPEN_ROUTE_EVENT` 对应的托盘「打开待办」事件。 */
const TRAY_OPEN_ROUTE_EVENT = "tray-open-route";

/** 远程授权页的固定路由；配对参数不进入路由，只通过 Rust 内存传递。 */
const PAIR_ROUTE = "/pair-login";

function isPairRoute(route: string) {
  const path = route.split("?")[0].replace(/\/+$/, "");
  return path === PAIR_ROUTE;
}

export function DeepLinkNavigation() {
  const { push, replace } = useLogicalNavigation();
  const child = isChildDocument();

  useEffect(() => {
    // 深链接事件是应用级广播，子窗口各自响应会重复压入逻辑栈。
    if (child) return;
    let cleanup: (() => void) | undefined;

    const handlePairRoute = async (route: string) => {
      try {
        const state = await invoke<Record<string, unknown>>("get_auth_state");
        if ("Authenticated" in state) {
          await pairLoginClientDial(route);
          await push(PAIR_ROUTE);
          return;
        }
        // 未登录的新设备：暂存配对目标，进入初始化登录步骤后主动拨入对方。
        setPendingPairTarget(route);
        await replace("/");
      } catch (error) {
        toast.danger("无法打开授权页面", { description: errorMessage(error) });
      }
    };

    void setupDeepLinkListener((route) => {
      if (isPairRoute(route)) {
        void handlePairRoute(route);
        return;
      }
      // 根路由（课表提醒的「回首页」）要在当前窗口内替换：Android 上 push 会
      // 走 openLogicalWindow 新开一个首页子窗口，而不是把主窗口退回首页。
      if (route === "/") void replace("/");
      else void push(route);
    }).then((c) => {
      cleanup = c;
    });

    return () => {
      cleanup?.();
    };
  }, [push, replace, child]);

  useEffect(() => {
    // 托盘待办点击只投递到主窗口；复用 push 让目标逻辑页面以独立窗口打开。
    if (child || !("__TAURI_INTERNALS__" in window)) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<{ route?: string }>(TRAY_OPEN_ROUTE_EVENT, (event) => {
      const route = event.payload?.route;
      if (typeof route === "string" && route.startsWith("/")) void push(route);
    }).then((value) => {
      if (disposed) value();
      else unlisten = value;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [push, child]);

  return null;
}
