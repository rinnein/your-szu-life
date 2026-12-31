import { useCallback, useEffect, useRef, useState } from "react";
import { useSearch } from "@tanstack/react-router";
import { Card, Dialog, LoadingIndicator, Button } from "material/react";
import { Banner } from "../ui";
import { LuLogIn } from "react-icons/lu";
import { PageShell } from "../components";
import { useLogicalNavigation } from "../logical-navigation";
import { useEnrollment } from "./use-enrollment";
import { ModuleHeader, OperationError } from "./shared";
import { BatchInfo, OnlineUsers } from "./SchoolInfo";
import CaptchaInput from "./CaptchaInput";
import AccessModes from "./AccessModes";
import { cachePath, canSelect, useCacheMode } from "./view-mode";
import type { Snapshot } from "./model";
import { OcrModelRequiredDialog } from "../OcrModelGate";
import { useOcrModelStatus } from "../OcrModelSettings";
export function safeReturn(path?: string) {
  return path?.startsWith("/study/enrollment") &&
    !path.startsWith("/study/enrollment/login") &&
    [
      "/study/enrollment",
      "/study/enrollment/selected",
      "/study/enrollment/tasks",
      "/study/enrollment/timetable",
      "/study/enrollment/settings",
    ].includes(path.split("?")[0])
    ? path
    : "/study/enrollment";
}
type SessionCheck = {
  status: "checking" | "ready" | "complete" | "waitingForPeer";
  message?: string;
};

function hasAuthenticatedSession(snapshot: Snapshot | undefined) {
  return !!snapshot?.loggedIn && (snapshot.authentication ?? "authenticated") === "authenticated";
}

export default function LoginPage() {
  const cacheOnly = useCacheMode();
  const { snapshot: s, run, pending, errors, official } = useEnrollment(cacheOnly);
  const nav = useLogicalNavigation();
  const navRef = useRef(nav);
  navRef.current = nav;
  const { returnTo } = useSearch({ from: "/study/enrollment/login" });
  const returnToRef = useRef(returnTo);
  returnToRef.current = returnTo;
  const [showCaptcha, setShowCaptcha] = useState(false);
  const [ocrRequired, setOcrRequired] = useState(false);
  const [loginConfirmed, setLoginConfirmed] = useState(false);
  const [loginConfirmationOpen, setLoginConfirmationOpen] = useState(false);
  const [sessionCheck, setSessionCheck] = useState<SessionCheck>({ status: "checking" });
  const sessionAttempt = useRef(0);
  const checkedScope = useRef<string | null>(null);
  const currentSnapshot = useRef(s);
  currentSnapshot.current = s;
  const checkedSnapshot = useRef(s);
  const returnedToCurrentSession = useRef(false);
  const sessionScope = s
    ? JSON.stringify([s.context.student, s.context.term, s.context.batch, s.context.campus, s.mode])
    : null;
  const ocrStatus = useOcrModelStatus();
  const returnToEnrollment = useCallback(() => {
    if (returnedToCurrentSession.current) return;
    returnedToCurrentSession.current = true;
    sessionAttempt.current += 1;
    setSessionCheck({ status: "ready" });
    void navRef.current.replace(safeReturn(returnToRef.current));
  }, []);
  const checkSession = useCallback(() => {
    const attempt = ++sessionAttempt.current;
    const snapshotAtStart = currentSnapshot.current;
    setSessionCheck({ status: "checking" });
    void run<{ status: string; message?: string; snapshot?: Snapshot }>({ type: "session" }).then(
      (value) => {
        if (attempt !== sessionAttempt.current) return;
        const latest = currentSnapshot.current;
        checkedSnapshot.current = latest;
        if (
          value?.status === "ready" ||
          (latest !== snapshotAtStart && hasAuthenticatedSession(latest) && canSelect(latest))
        ) {
          returnToEnrollment();
          return;
        }
        if (latest !== snapshotAtStart && hasAuthenticatedSession(latest)) {
          sessionAttempt.current += 1;
          setSessionCheck({ status: "complete" });
          return;
        }
        if (value?.status === "waitingForPeer") {
          setSessionCheck({
            status: "waitingForPeer",
            message: value.message ?? "正在等待其他设备返回共享选课会话",
          });
          return;
        }
        setSessionCheck({
          status: "complete",
          ...(value?.status === "unavailable"
            ? { message: value.message ?? "暂时无法检查共享选课会话，请重试" }
            : {}),
        });
      },
    );
  }, [returnToEnrollment, run]);
  const done = (value: Snapshot | undefined) => {
    if (value?.loggedIn) {
      setShowCaptcha(false);
      setOcrRequired(false);
      setLoginConfirmed(false);
    }
    if (canSelect(value)) returnToEnrollment();
  };
  useEffect(() => {
    if (cacheOnly || s === checkedSnapshot.current || !hasAuthenticatedSession(s)) return;
    if (canSelect(s)) {
      returnToEnrollment();
      return;
    }
    if (sessionCheck.status === "checking") return;
    checkedSnapshot.current = s;
    sessionAttempt.current += 1;
    setSessionCheck({ status: "complete" });
  }, [cacheOnly, s, sessionCheck.status, returnToEnrollment]);
  useEffect(() => {
    setShowCaptcha(false);
    setOcrRequired(false);
    setLoginConfirmed(false);
    setLoginConfirmationOpen(false);
  }, [s?.context.student, s?.context.term, s?.context.batch, s?.context.campus, s?.mode]);
  const startLogin = () => {
    if (sessionCheck.status !== "complete" || !s) return;
    setLoginConfirmationOpen(false);
    setLoginConfirmed(true);
    if (!ocrStatus || ocrStatus.status === "ready") setShowCaptcha(true);
    else setOcrRequired(true);
  };
  useEffect(() => {
    if (loginConfirmed && ocrStatus?.status === "ready" && ocrRequired) {
      setOcrRequired(false);
      setShowCaptcha(true);
    }
  }, [loginConfirmed, ocrStatus?.status, ocrRequired]);
  useEffect(() => {
    if (cacheOnly) {
      void navRef.current.replace(cachePath("/study/enrollment"));
      return;
    }
    if (returnedToCurrentSession.current) return;
    if (sessionScope === null) {
      if (checkedScope.current !== null) sessionAttempt.current += 1;
      checkedScope.current = null;
      setSessionCheck({ status: "checking" });
      return;
    }
    if (checkedScope.current === sessionScope) return;
    checkedScope.current = sessionScope;
    checkSession();
    return () => {
      sessionAttempt.current += 1;
      if (checkedScope.current === sessionScope) checkedScope.current = null;
    };
  }, [cacheOnly, checkSession, sessionScope]);
  const accessModesReady =
    sessionCheck.status === "complete" && !showCaptcha && !loginConfirmed && !loginConfirmationOpen;
  const canChooseAccessMode = accessModesReady || sessionCheck.status === "waitingForPeer";
  const confirmingAdmission = s?.admission === "unchecked" || s?.admission === "initializing";
  if (cacheOnly)
    return (
      <PageShell>
        <LoadingIndicator size={24} aria-label="正在打开只读缓存" />
      </PageShell>
    );
  return (
    <PageShell>
      <Dialog
        open={loginConfirmationOpen}
        headline="确认登录选课"
        onClose={() => setLoginConfirmationOpen(false)}
      >
        <p>重新登录选课可能使其他已登录端下线。</p>
        <div slot="actions" className="flex w-full items-center justify-end gap-2">
          <Button variant="text" onClick={() => setLoginConfirmationOpen(false)}>
            取消
          </Button>
          <Button onClick={startLogin}>继续登录</Button>
        </div>
      </Dialog>
      <OcrModelRequiredDialog
        status={ocrStatus}
        isOpen={ocrRequired && loginConfirmed}
        onOpenChange={(open) => {
          setOcrRequired(open && loginConfirmed);
          if (!open) setLoginConfirmed(false);
        }}
        onSuccess={() => {
          if (!loginConfirmed) return;
          setOcrRequired(false);
          setShowCaptcha(true);
        }}
      />
      <ModuleHeader title="登录选课系统" description="选择访问方式，进入本科选课工作台" />

      <div className="mx-auto grid w-full max-w-2xl gap-7">
        <Card
          variant="outlined"
          headline="连接学校选课系统"
          subhead="优先恢复已有会话。WebVPN 额外认证在学校官方窗口完成。"
        >
          <div className="grid gap-5 p-4 pt-0">
            <AccessModes
              autoSelect={accessModesReady}
              enabled={accessModesReady}
              canChoose={canChooseAccessMode}
            />
            {sessionCheck.status === "checking" && (
              <p role="status" className="text-sm text-muted">
                正在检查已有选课会话
              </p>
            )}
            {(sessionCheck.status === "waitingForPeer" || sessionCheck.message) && (
              <Banner status="warning">
                <Banner.Title>
                  {sessionCheck.status === "waitingForPeer"
                    ? "正在等待共享选课会话"
                    : "暂时无法恢复已有会话"}
                </Banner.Title>
                <Banner.Description>
                  {sessionCheck.message || "可以重新检查，或确认后继续登录"}
                </Banner.Description>
                <Button
                  size="xs"
                  variant="tonal"
                  disabled={!!pending.session}
                  onClick={checkSession}
                >
                  重新检查会话
                </Button>
              </Banner>
            )}
            {s && (
              <>
                <BatchInfo account={s.context.student} mode={s.mode} />
                <OnlineUsers account={s.context.student} mode={s.mode} />
              </>
            )}
            {s?.loggedIn && !canSelect(s) && (
              <Banner status={confirmingAdmission ? "info" : "warning"}>
                <Banner.Title>
                  {confirmingAdmission ? "正在确认个人选课准入" : "登录成功，当前暂不可选课"}
                </Banner.Title>
                <Banner.Description>
                  {s.admissionMessage ||
                    (confirmingAdmission
                      ? "已登录，正在核验当前批次的个人准入。"
                      : "暂时无法确认当前批次准入状态")}
                </Banner.Description>
                <div className="mt-3 flex flex-wrap gap-2">
                  <Button
                    size="xs"
                    variant="tonal"
                    onClick={() => void nav.replace(cachePath(safeReturn(returnTo)))}
                  >
                    查看只读缓存
                  </Button>
                  <Button
                    size="xs"
                    variant="tonal"
                    disabled={!!pending.session}
                    onClick={() =>
                      void run<{ status: string; snapshot: Snapshot }>({ type: "session" }).then(
                        (v) => v && done(v.snapshot),
                      )
                    }
                  >
                    重新检查准入
                  </Button>
                  <Button
                    size="xs"
                    variant="tonal"
                    disabled={!!pending.official}
                    onClick={() => void official()}
                  >
                    打开学校官网
                  </Button>
                </div>
              </Banner>
            )}
            <OperationError message={errors.snapshot || errors.session} />
            <OperationError message={errors.official} />
            <Button
              size="m"
              disabled={
                !s ||
                sessionCheck.status !== "complete" ||
                loginConfirmationOpen ||
                showCaptcha ||
                !!pending.login ||
                !!pending.solve
              }
              onClick={() => setLoginConfirmationOpen(true)}
            >
              <LuLogIn />
              {sessionCheck.status === "checking"
                ? "正在检查已有会话…"
                : sessionCheck.status === "waitingForPeer"
                  ? "等待共享会话"
                  : s?.loggedIn && !canSelect(s)
                    ? "重新登录"
                    : "登录并进入选课"}
            </Button>
            {!!pending.login && (
              <p className="text-center text-sm text-muted">正在获取验证码并验证登录…</p>
            )}
            <Button
              variant="tonal"
              onClick={() => void nav.replace(cachePath(safeReturn(returnTo)))}
            >
              不登录，查看只读缓存
            </Button>
            {showCaptcha && s && (
              <CaptchaInput
                key={`${s.context.student}:${s.mode}`}
                onAuthenticated={done}
                onModelRequired={() => {
                  if (loginConfirmed) setOcrRequired(true);
                }}
              />
            )}
          </div>
        </Card>
      </div>
    </PageShell>
  );
}
