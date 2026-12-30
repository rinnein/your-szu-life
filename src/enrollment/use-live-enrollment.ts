import { useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";

export function useLiveEnrollment(enabled: boolean) {
  useEffect(() => {
    if (!enabled) return;
    const send = (active: boolean) =>
      void invoke("enrollment_command", { action: { type: "live", active } }).catch(() => {});
    const update = () => send(document.visibilityState === "visible");
    update();
    const lease = window.setInterval(update, 20_000);
    document.addEventListener("visibilitychange", update);
    return () => {
      window.clearInterval(lease);
      document.removeEventListener("visibilitychange", update);
      send(false);
    };
  }, [enabled]);
}
