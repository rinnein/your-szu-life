import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { LoadingIndicator, Button } from "material/react";
import { toast } from "../ui";
import { useEnrollment } from "./use-enrollment";
import type { Snapshot } from "./model";
type Point = [number, number];
type Reply = {
  status: string;
  challengeId?: string;
  image?: string;
  revision?: number;
  index?: number;
  point?: Point;
  snapshot?: Snapshot;
  message?: string;
};
type View = {
  image?: string;
  id?: string;
  points: Point[];
  phase: "loading" | "auto" | "manual" | "submitting";
  message: string;
};
const paint = () =>
  new Promise<void>((resolve) =>
    requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
  );
const MAX_AUTO_ATTEMPTS = 3;
export default function CaptchaInput({
  onAuthenticated,
  onModelRequired,
}: {
  onAuthenticated: (s: Snapshot) => void;
  onModelRequired?: () => void;
}) {
  const { run, errors } = useEnrollment();
  const [view, setView] = useState<View>({
    points: [],
    phase: "loading",
    message: "正在获取验证码",
  });
  const region = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (view.image) region.current?.scrollIntoView?.({ block: "nearest" });
  }, [view.image]);
  const current = useRef(view);
  const revision = useRef(0);
  const flow = useRef(crypto.randomUUID());
  const alive = useRef(true);
  const manualPoints = useRef(false);
  const autoAttempts = useRef(0);
  const autoExhausted = useRef(false);
  const notify = useRef(onAuthenticated);
  notify.current = onAuthenticated;
  const update = (patch: Partial<View>) => {
    current.current = { ...current.current, ...patch };
    if (alive.current) setView(current.current);
  };
  const valid = (r: number) => alive.current && revision.current === r;
  const request = (type: string, r: number, extra: Record<string, unknown> = {}) =>
    run<Reply>({ type, flow: flow.current, revision: r, ...extra }, "captchaFlow");
  const cancel = (discard = false) => {
    const r = ++revision.current;
    void invoke("enrollment_command", {
      action: { type: "captchaCancel", flow: flow.current, revision: r, discard },
    }).catch(() => {});
    return r;
  };
  const lastFlowErrorRef = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (errors.captchaFlow && errors.captchaFlow !== lastFlowErrorRef.current) {
      lastFlowErrorRef.current = errors.captchaFlow;
      toast.danger(errors.captchaFlow);
    }
  }, [errors.captchaFlow]);

  const authenticated = (reply: Reply | undefined) => {
    if (reply?.status === "authenticated" && reply.snapshot?.loggedIn) {
      notify.current(reply.snapshot);
      return true;
    }
    return false;
  };
  const prepare = async (r: number, automatic: boolean) => {
    manualPoints.current = false;
    autoExhausted.current = false;
    update({
      phase: "loading",
      id: undefined,
      image: undefined,
      points: [],
      message: "正在获取验证码",
    });
    const reply = await request("captchaPrepare", r);
    if (!valid(r)) return false;
    if (reply?.status === "modelMissing") {
      onModelRequired?.();
      update({ phase: "manual", message: "请先安装本地 OCR 模型" });
      return false;
    }
    if (authenticated(reply)) return false;
    if (reply?.status !== "challenge" || !reply.image || !reply.challengeId) {
      update({ phase: "manual", message: "获取未完成，可重新获取验证码", id: undefined });
      return false;
    }
    update({
      id: reply.challengeId,
      image: reply.image,
      points: [],
      phase: automatic ? "auto" : "manual",
      message: automatic ? "正在自动识别" : "按顶部顺序点选四个字",
    });
    await paint();
    return valid(r);
  };
  const submit = async (r: number, automatic: boolean) => {
    if (
      !valid(r) ||
      !current.current.id ||
      current.current.points.length !== 4 ||
      current.current.phase === "submitting"
    )
      return "stop";
    update({ phase: "submitting", message: "正在提交登录" });
    const reply = await request("captchaSubmit", r, {
      challengeId: current.current.id,
      points: current.current.points,
    });
    if (!valid(r)) return "stop";
    if (authenticated(reply)) return "stop";
    if (reply?.status === "rejected" && automatic && autoAttempts.current < MAX_AUTO_ATTEMPTS)
      return "retry";
    update({
      id: undefined,
      image: undefined,
      points: [],
      phase: "manual",
      message:
        reply?.status === "rejected"
          ? "验证码未通过，请点击「换一张」后重新点选"
          : (reply?.message ?? "本次登录未完成，请重新检查登录状态"),
    });
    return "stop";
  };
  const automate = async (r: number, needsImage: boolean) => {
    if (needsImage) {
      autoAttempts.current += 1;
      if (!(await prepare(r, true))) return;
    } else {
      autoAttempts.current += 1;
    }
    while (valid(r) && current.current.id) {
      update({ phase: "auto", message: "正在自动识别，点击图片即可接管" });
      const id = current.current.id;
      const accepted = [...current.current.points];
      const reply = await request("captchaPoint", r, { challengeId: id, points: accepted });
      if (!valid(r)) return;
      if (reply?.status === "modelMissing") {
        onModelRequired?.();
        update({ phase: "manual", message: "请先安装本地 OCR 模型" });
        return;
      }
      let retry = false;
      if (
        reply?.status === "point" &&
        reply.challengeId === id &&
        reply.revision === r &&
        reply.index === accepted.length &&
        reply.point
      ) {
        if (current.current.points.length !== accepted.length) return;
        update({ points: [...accepted, reply.point] });
        if (current.current.points.length === 4) {
          retry = (await submit(r, true)) === "retry";
          if (!retry) return;
        } else {
          await paint();
          continue;
        }
      } else if (
        (reply?.status === "structural" || reply?.status === "uncertain") &&
        !manualPoints.current
      ) {
        retry = true;
      } else {
        update({
          phase: "manual",
          message: accepted.length
            ? "已保留标记，请继续点选剩余的字"
            : "自动识别未完成，请手动点选",
        });
        return;
      }
      if (retry) {
        if (autoAttempts.current >= MAX_AUTO_ATTEMPTS) {
          autoExhausted.current = true;
          update({
            phase: "manual",
            message: accepted.length
              ? "已保留标记，请继续点选剩余的字"
              : "自动识别未完成，请手动点选",
          });
          return;
        }
        update({ phase: "auto", message: "自动识别未完成，正在更换验证码重试" });
        autoAttempts.current += 1;
        if (!(await prepare(r, true))) return;
      }
    }
  };
  useEffect(() => {
    alive.current = true;
    const r = ++revision.current;
    autoAttempts.current = 0;
    manualPoints.current = false;
    void automate(r, true);
    return () => {
      alive.current = false;
      cancel(true);
    };
  }, []);
  const locked = view.phase === "submitting" || view.phase === "loading";
  return (
    <div
      ref={region}
      className="grid justify-items-center gap-3 rounded-xl bg-default p-4"
      aria-label="验证码填写"
    >
      <p role="status" className="text-sm">
        {view.message}
      </p>
      {view.image ? (
        <button
          type="button"
          disabled={locked || !view.id}
          aria-label="点选验证码"
          className="relative aspect-[25/8] w-full max-w-[375px] disabled:cursor-wait"
          onClick={(e) => {
            if (
              current.current.phase === "submitting" ||
              !current.current.id ||
              current.current.points.length >= 4
            )
              return;
            const r = cancel();
            const box = e.currentTarget.getBoundingClientRect();
            const point: Point = [
              Math.min(249, Math.max(0, Math.floor(((e.clientX - box.left) * 250) / box.width))),
              Math.min(79, Math.max(0, Math.floor(((e.clientY - box.top) * 80) / box.height))),
            ];
            manualPoints.current = true;
            update({ phase: "manual", message: "手动点选：满四个点后自动登录" });
            if (current.current.points.some((p) => p[0] === point[0] && p[1] === point[1])) return;
            update({ points: [...current.current.points, point] });
            if (current.current.points.length === 4) void submit(r, false);
          }}
        >
          <img
            src={view.image}
            className="size-full"
            width={250}
            height={80}
            alt="学校点选验证码"
            draggable={false}
          />
          {view.points.map(([x, y], i) => (
            <span
              key={i}
              className="pointer-events-none absolute rounded bg-accent px-1 text-accent-foreground"
              style={{
                left: (x / 250) * 100 + "%",
                top: (y / 80) * 100 + "%",
                transform: "translate(-50%,-50%)",
              }}
              aria-label={`标记 ${i + 1}`}
            >
              {i + 1}
            </span>
          ))}
        </button>
      ) : view.phase === "loading" ? (
        <LoadingIndicator size={24} aria-label="正在获取验证码" />
      ) : null}
      <div className="flex flex-wrap items-center justify-center gap-2">
        <Button
          size="xs"
          variant="tonal"
          disabled={locked || !view.id || view.phase === "auto"}
          onClick={() => {
            const r = cancel();
            const fresh = current.current.points.length === 0 && autoExhausted.current;
            if (current.current.points.length === 0) manualPoints.current = false;
            autoAttempts.current = 0;
            update({ phase: "auto" });
            void automate(r, fresh);
          }}
        >
          自动识别
        </Button>
        {view.points.length > 0 && view.id && (
          <Button
            size="xs"
            variant="text"
            disabled={locked}
            onClick={() => {
              cancel();
              const points = current.current.points.slice(0, -1);
              if (points.length === 0) manualPoints.current = false;
              update({
                points,
                phase: "manual",
                message: "已撤销上一点，请继续点选",
              });
            }}
          >
            撤销上一点
          </Button>
        )}
        <Button
          size="xs"
          variant="text"
          disabled={locked || !view.id}
          onClick={() => {
            cancel();
            manualPoints.current = false;
            autoAttempts.current = 0;
            update({ points: [], phase: "manual", message: "按顶部顺序点选四个字" });
          }}
        >
          重选
        </Button>
        <Button
          size="xs"
          variant="text"
          disabled={locked}
          onClick={() => {
            const r = cancel();
            manualPoints.current = false;
            autoAttempts.current = 0;
            void prepare(r, false);
          }}
        >
          换一张
        </Button>
      </div>
    </div>
  );
}
