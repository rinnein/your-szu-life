import { FeatureGrid, type Feature } from "./components";
import { PageSurface } from "./shell/PageSurface";
import { TopAppBar } from "./shell/TopAppBar";
import { AuthGate } from "./shell/AuthGate";
import { FaWallet, FaWifi } from "react-icons/fa6";
import { LuCreditCard, LuZap } from "react-icons/lu";

const LIFE_FEATURES: readonly Feature[] = [
  {
    label: "校园网登录",
    icon: FaWifi,
    description: "教工区 + 宿舍区 | 自动登录",
    to: "/life/campus-network",
  },
  {
    label: "校园卡",
    icon: LuCreditCard,
    description: "校园卡充值与查询",
    to: "/life/campus-payments/card",
  },
  {
    label: "电费/查电量",
    icon: LuZap,
    description: "剩余电量、用电记录与电费充值",
    to: "/life/campus-payments/electricity",
  },
  {
    label: "网费",
    icon: FaWallet,
    description: "校园网套餐办理与续费",
    to: "/life/campus-payments/network",
  },
];

export default function LifePage() {
  return (
    <AuthGate>
      <PageSurface maxWidth="2xl">
        <TopAppBar title="生活" description="校园网、校园卡与宿舍用电服务" showBack={false} />
        <FeatureGrid features={LIFE_FEATURES} />
      </PageSurface>
    </AuthGate>
  );
}
