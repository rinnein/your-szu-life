import { useLogicalNavigation } from "./logical-navigation";
import { Outlet, useLocation } from "@tanstack/react-router";
import { useEffect } from "react";
import { LoadingIndicator, Tab, Tabs } from "material/react";
import { useAuth } from "./auth";
import {
  CAMPUS_PAYMENTS_ROUTES,
  ELECTRICITY_TABS,
  saveLastCampusPaymentsRoute,
} from "./campus-payments";
import { ModuleHeader, PageShell } from "./components";
import { nameTablist } from "./ui/tablist";

export default function CampusPaymentsPage() {
  const { state } = useAuth();
  const navigation = useLogicalNavigation();
  const location = useLocation();
  const authenticated = "Authenticated" in state;
  const checking = "Checking" in state;

  useEffect(() => {
    if (!authenticated && !checking) void navigation.back();
  }, [authenticated, checking, navigation]);

  useEffect(() => {
    if ((CAMPUS_PAYMENTS_ROUTES as readonly string[]).includes(location.pathname)) {
      saveLastCampusPaymentsRoute(location.pathname);
    }
  }, [location.pathname]);

  if (!authenticated) {
    if (checking)
      return (
        <PageShell centered>
          <LoadingIndicator size={40} aria-label="正在检查统一认证状态" />
        </PageShell>
      );
    return null;
  }

  const electricity = ELECTRICITY_TABS.some((tab) => tab.path === location.pathname);
  const title = electricity
    ? "电费/查电量"
    : location.pathname.endsWith("/card")
      ? "校园卡"
      : "网费";
  if (!CAMPUS_PAYMENTS_ROUTES.includes(location.pathname)) return <Outlet />;

  return (
    <PageShell maxWidth="xl">
      <ModuleHeader title={title} />
      <div className="grid gap-8">
        {electricity && (
          <Tabs
            ref={(host) => nameTablist(host, "宿舍电费服务")}
            value={location.pathname}
            onChange={(event) => {
              const tab = ELECTRICITY_TABS.find((item) => item.path === event.detail.value);
              if (tab) void navigation.replace(tab.path, { resetScroll: false });
            }}
          >
            {ELECTRICITY_TABS.map((tab) => (
              <Tab key={tab.path} value={tab.path}>
                {tab.label}
              </Tab>
            ))}
          </Tabs>
        )}
        <Outlet />
      </div>
    </PageShell>
  );
}
