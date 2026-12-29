import { useState, type ReactNode } from "react";
import { Card, Button } from "material/react";
import { QRCodeSVG } from "qrcode.react";
import { LuCopy } from "react-icons/lu";
import { copyText } from "./clipboard";
import { toast } from "./ui";
import { WECHAT_SERVICES } from "./campus-payments";

export function WeChatServiceCard({
  service,
  icon,
}: {
  service: (typeof WECHAT_SERVICES)[number]["id"];
  icon: ReactNode;
}) {
  const data = WECHAT_SERVICES.find((x) => x.id === service)!;
  const [copying, setCopying] = useState(false);
  const copy = async () => {
    if (copying) return;
    setCopying(true);
    if (await copyText(data.url)) toast.success("链接已复制，请在微信内粘贴打开");
    else toast.warning("无法自动复制，请长按或选择下方完整链接手动复制");
    setCopying(false);
  };
  return (
    <Card className="payments-card" aria-labelledby={data.id + "-heading"} variant="outlined">
      <div
        slot="headline"
        className="payments-card-title flex items-center gap-2"
        id={data.id + "-heading"}
      >
        {icon}
        <span>{data.id === "campus-card" ? "校园卡微信服务" : "电费充值"}</span>
      </div>
      <div slot="subhead">{data.description}</div>
      <div className="payments-wechat-content">
        <p className="payments-instruction">复制链接后在微信内打开，或使用微信扫码</p>
        <Button
          variant="tonal"
          aria-label={"复制" + data.title + "链接"}
          disabled={copying}
          onClick={() => void copy()}
        >
          <LuCopy aria-hidden="true" />
          {copying ? "正在复制…" : "复制链接"}
        </Button>
        <code className="payments-link" tabIndex={0} aria-label={data.title + "完整链接"}>
          {data.url}
        </code>
        <figure className="payments-qr">
          <QRCodeSVG
            value={data.url}
            size={208}
            level="M"
            marginSize={4}
            title={data.title + "微信二维码"}
            role="img"
            aria-label={data.title + "微信二维码"}
          />
          <figcaption>使用微信扫码打开{data.title}服务</figcaption>
        </figure>
      </div>
    </Card>
  );
}
