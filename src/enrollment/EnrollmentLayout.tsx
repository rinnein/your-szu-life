import { useEffect, useRef, useState } from "react";
import { Outlet, useLocation } from "@tanstack/react-router";
import { LoadingIndicator, Button } from "material/react";
import { AdaptiveTabs, Banner, Chip } from "../ui";
import {
  LuBookOpen,
  LuCalendarDays,
  LuCheckCheck,
  LuListOrdered,
  LuSettings,
} from "react-icons/lu";
import { PageShell } from "../components";
import { useLogicalNavigation } from "../logical-navigation";
import { useEnrollment } from "./use-enrollment";
import { useWebvpnGate } from "./webvpn-gate";
import { ModuleHeader, OperationError } from "./shared";
import { enrollmentPages } from "./navigation";
import { useCacheMode, cachePath, livePath, canSelect } from "./view-mode";
import { OnlineUsers } from "./SchoolInfo";
import type { Snapshot } from "./model";
import { useLiveEnrollment } from "./use-live-enrollment";
const icons = [LuBookOpen, LuCheckCheck, LuListOrdered, LuCalendarDays, LuSettings];
function hasAuthenticatedSession(snapshot: Snapshot | undefined) {
  return !!snapshot?.loggedIn && (snapshot.authentication ?? "authenticated") === "authenticated";
}
export default function EnrollmentLayout() {
  const cacheOnly = useCacheMode();
  const { snapshot, run, errors, official, pending } = useEnrollment(cacheOnly);
  const webvpnGate = useWebvpnGate();
  const location = useLocation();
  const nav = useLogicalNavigation();
  const [checked, setChecked] = useState(false);
  const [unavailable, setUnavailable] = useState("");
  const account = useRef<string | undefined>(undefined);
  const gateAsked = useRef(false);
  const mounted = useRef(true);
  const verificationAttempt = useRef(0);
  const currentSnapshot = useRef(snapshot);
  currentSnapshot.current = snapshot;
  const currentLocation = useRef(location);
  currentLocation.current = location;
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      verificationAttempt.current += 1;
    };
  }, []);
  const login = location.pathname === "/study/enrollment/login";
  const path = location.pathname.replace(/\/$/, "");
  useLiveEnrollment(!cacheOnly);
  const pages = enrollmentPages
    .map((p, i) => ({
      ...p,
      Icon: icons[i],
      label:
        p.path === "/study/enrollment/selected" && snapshot?.stage === "preselect"
          ? "我的志愿"
          : p.label,
    }))
    .filter((p) => p.path !== "/study/enrollment/tasks" || snapshot?.stage === "direct");
  const verify = () => {
    if (cacheOnly) {
      setChecked(true);
      return;
    }
    const attempt = ++verificationAttempt.current;
    const snapshotAtStart = currentSnapshot.current;
    const expectedStudent = snapshotAtStart?.context.student;
    void run<{ status: string; message?: string; snapshot: Snapshot }>({ type: "session" }).then(
      (result) => {
        if (!mounted.current || attempt !== verificationAttempt.current) return;
        const latest = currentSnapshot.current;
        if (expectedStudent && latest?.context.student !== expectedStudent) return;
        if (latest !== snapshotAtStart && hasAuthenticatedSession(latest)) {
          setChecked(true);
          setUnavailable("");
          return;
        }
        setChecked(true);
        if (!result) return;
        if (result.status === "required" || result.status === "restricted") {
          setUnavailable("");
          const target = currentLocation.current.href;
          void nav.replace(`/study/enrollment/login?returnTo=${encodeURIComponent(target)}`);
        } else if (result.status === "unavailable" || result.status === "waitingForPeer")
          setUnavailable(
            result.message ??
              (result.status === "waitingForPeer"
                ? "正在等待其他设备返回共享选课会话"
                : "学校暂时无法连接，可继续查看缓存"),
          );
        else setUnavailable("");
      },
    );
  };
  useEffect(() => {
    if (cacheOnly) {
      account.current = undefined;
      setChecked(true);
      return;
    }
    if (!snapshot) return;
    if (login) {
      account.current = snapshot.context.student;
      return;
    }
    if (account.current === snapshot.context.student) return;
    account.current = snapshot.context.student;
    verify();
  }, [snapshot?.context.student, login, cacheOnly]);
  useEffect(() => {
    if (!unavailable || !hasAuthenticatedSession(snapshot)) return;
    verificationAttempt.current += 1;
    setUnavailable("");
    setChecked(true);
  }, [unavailable, snapshot?.loggedIn, snapshot?.authentication]);
  // 校外访问模式下进入选课区时，只在确实需要 2FA 时问一次是否立即认证。
  useEffect(() => {
    if (cacheOnly || login || !checked || unavailable || pending.session || gateAsked.current)
      return;
    if (snapshot?.mode !== "webvpn") return;
    gateAsked.current = true;
    void webvpnGate("继续使用校外 WebVPN 访问");
  }, [cacheOnly, login, checked, unavailable, pending.session, snapshot?.mode, webvpnGate]);
  const change = (target: string) => {
    if (target === path) return;
    if (target === "/study/enrollment") {
      void nav.back();
      return;
    }
    const destination = cacheOnly ? cachePath(target) : target;
    if (path === "/study/enrollment") void nav.push(destination);
    else void nav.replace(destination, { resetScroll: false });
  };
  if (login) return <Outlet />;
  const page = pages.find((p) => p.path === path) ?? pages[0];
  return (
    <PageShell>
      <div className="mx-auto w-full max-w-[1440px] min-w-0">
        <ModuleHeader
          title={page.label}
          backLabel={path === "/study/enrollment" ? "返回上一页" : "返回选课"}
          description={[
            snapshot?.batchName,
            snapshot?.deadline ? `截止 ${snapshot.deadline}` : "",
            snapshot?.closed ? "当前已关闭" : "",
          ]
            .filter(Boolean)
            .join(" · ")}
        />
        <div className="mb-4 flex flex-wrap items-center gap-2">
          {!cacheOnly && snapshot && (
            <OnlineUsers account={snapshot.context.student} mode={snapshot.mode} />
          )}
          <Chip size="sm" variant="soft">
            {cacheOnly
              ? "只读缓存"
              : !checked
                ? "验证会话中"
                : snapshot?.loggedIn
                  ? "已登录"
                  : "未登录"}{" "}
            · {snapshot?.mode === "webvpn" ? "WebVPN" : "校内访问"}
          </Chip>
          {cacheOnly && (
            <Button
              size="xs"
              variant="tonal"
              onClick={() =>
                void nav.replace(
                  `/study/enrollment/login?returnTo=${encodeURIComponent(livePath(location.href))}`,
                )
              }
            >
              退出缓存模式
            </Button>
          )}
          {snapshot?.loggedIn && !cacheOnly && (
            <Button
              size="xs"
              variant="tonal"
              disabled={!!pending.official}
              onClick={() => void official()}
            >
              打开学校官网
            </Button>
          )}
          {snapshot && !canSelect(snapshot) && !cacheOnly && (
            <Button
              size="xs"
              variant="tonal"
              onClick={() =>
                void nav.replace(
                  `/study/enrollment/login?returnTo=${encodeURIComponent(location.href)}`,
                )
              }
            >
              登录选课
            </Button>
          )}
          {snapshot?.running && (
            <Button size="xs" variant="tonal" onClick={() => change("/study/enrollment/tasks")}>
              后台任务运行中
            </Button>
          )}
        </div>

        <div className="grid gap-5">
          <OperationError
            message={errors.snapshot || errors.session || errors.official}
            onRetry={verify}
          />
          {unavailable && (
            <Banner status="warning">
              <Banner.Title>选课会话暂未恢复</Banner.Title>
              <Banner.Description>{unavailable}</Banner.Description>
              <Button size="xs" variant="tonal" disabled={!!pending.session} onClick={verify}>
                重新检查会话
              </Button>
            </Banner>
          )}
          {cacheOnly && (
            <p className="text-sm text-muted">
              仅浏览本地缓存，不自动连接选课系统。未缓存内容不会作为无课或未选课的依据。
            </p>
          )}
          <div className="min-w-0 lg:hidden">
            <AdaptiveTabs
              ariaLabel="选课导航"
              label="选课导航"
              value={path}
              onChange={change}
              items={pages.map(({ path, label, Icon }) => ({ value: path, label, icon: <Icon /> }))}
            />
          </div>
          <div className="grid min-w-0 gap-6 lg:grid-cols-[184px_minmax(0,1fr)]">
            <aside
              className="sticky top-20 hidden max-h-[calc(100vh-6rem)] self-start overflow-y-auto rounded-2xl bg-surface p-2 lg:block"
              aria-label="选课导航"
            >
              {pages.map((p) => {
                const { Icon } = p;
                return (
                  <Button
                    key={p.path}
                    className="mb-1 w-full justify-start"
                    variant={path === p.path ? "filled" : "text"}
                    onClick={() => change(p.path)}
                  >
                    <Icon />
                    {p.label}
                  </Button>
                );
              })}
              <div className="mt-4 border-t border-separator pt-3">
                <Button
                  className="w-full justify-start"
                  variant="text"
                  onClick={() => void nav.push("/study/academic")}
                >
                  学业完成查询
                </Button>
              </div>
            </aside>
            <section className="min-w-0">
              {!cacheOnly && !snapshot && !checked && !errors.snapshot ? (
                <LoadingIndicator size={24} aria-label="正在连接选课服务" />
              ) : (
                <Outlet />
              )}
            </section>
          </div>
        </div>
      </div>
    </PageShell>
  );
}
