import {
  FaCalendarCheck,
  FaCalendarDays,
  FaChartLine,
  FaClipboardCheck,
  FaGraduationCap,
  FaCirclePlay,
  FaVideo,
  FaWifi,
  FaWallet,
  FaGear,
  FaCircleInfo,
  FaClipboardList,
  FaBug,
} from "react-icons/fa6";
import { LuZap, LuCode, LuCreditCard } from "react-icons/lu";
import type { CommandItem } from "./types";

export function getLastVisitedOjGroupUrl(): string {
  try {
    const raw = localStorage.getItem("oj_last_visited");
    if (raw) {
      const parsed = JSON.parse(raw);
      if (parsed.siteId && parsed.groupId) {
        return `/study/oj?site=${encodeURIComponent(parsed.siteId)}&group=${encodeURIComponent(parsed.groupId)}`;
      }
    }
  } catch {
    // fallback
  }
  return "/study/oj";
}

export const COMMAND_LIST: CommandItem[] = [
  {
    id: "time",
    name: "课表",
    shortcuts: ["time"],
    description: "本周课程、学期课表与待签提醒",
    category: "学习",
    target: "/study/timetable",
    icon: FaCalendarDays,
    keywords: ["sk", "sksjb", "kechengbiao", "schedule", "timetable"],
  },
  {
    id: "oj",
    name: "OJ首页",
    shortcuts: ["oj"],
    description: "在线评测系统（OJ）首页与题库列表",
    category: "学习",
    target: "/study/oj",
    icon: LuCode,
    keywords: ["online judge", "ceyan", "tiku", "programming"],
  },
  {
    id: "ojzj",
    name: "最近测验列表",
    shortcuts: ["ojzj"],
    description: "最后一次打开的OJ的最后一次打开的班级的测验列表",
    category: "学习",
    target: getLastVisitedOjGroupUrl,
    icon: LuCode,
    keywords: ["zuijin", "banji", "zj", "recent contest"],
  },
  {
    id: "uooc",
    name: "UOOC任务",
    shortcuts: ["uooc", "mooc"],
    description: "优课在线视频学习与平时任务",
    category: "学习",
    target: "/study/uooc?tab=courses",
    icon: FaCirclePlay,
    keywords: ["youke", "shuake", "renwu", "video"],
  },
  {
    id: "patrol",
    name: "监察巡课",
    shortcuts: ["patrol", "xunke"],
    description: "督导巡课平台的课程直播与录播回放",
    category: "学习",
    target: "/study/patrol",
    icon: FaVideo,
    keywords: ["xunke", "jiancha", "zhibo", "lub", "live", "replay", "video"],
  },
  {
    id: "net",
    name: "校园网登录",
    shortcuts: ["net", "xyw"],
    description: "教工区与宿舍区校园网认证与登录",
    category: "生活",
    target: "/life/campus-network",
    icon: FaWifi,
    keywords: ["wangluo", "denglu", "wifi", "network", "portal"],
  },
  {
    id: "card",
    name: "校园卡",
    shortcuts: ["card", "xyk"],
    description: "校园卡充值与明细查询",
    category: "生活",
    target: "/life/campus-payments/card",
    icon: LuCreditCard,
    keywords: ["yikatong", "chongzhi", "yue", "card balance"],
  },
  {
    id: "network-fee",
    name: "网费",
    shortcuts: ["wf"],
    description: "校园网套餐办理与续费",
    category: "生活",
    target: "/life/campus-payments/network",
    icon: FaWallet,
    keywords: ["wangfei", "续费", "套餐"],
  },
  {
    id: "cdl",
    name: "查电量",
    shortcuts: ["cdl"],
    description: "宿舍剩余电量与用电明细查询",
    category: "生活",
    target: "/life/campus-payments/electricity",
    icon: LuZap,
    keywords: ["dianfei", "dianliang", "chadian", "power", "electricity"],
  },
  {
    id: "cdf",
    name: "充电费",
    shortcuts: ["cdf"],
    description: "通过官方微信服务办理宿舍电费充值",
    category: "生活",
    target: "/life/campus-payments/recharge",
    icon: FaWallet,
    keywords: ["chongdian", "chongzhi", "recharge", "pay electricity"],
  },
  {
    id: "settings",
    name: "设置",
    shortcuts: ["sz", "set", "settings"],
    description: "管理账户资料、本地模型与应用设置",
    category: "系统",
    target: "/settings",
    icon: FaGear,
    keywords: ["shezhi", "config", "preferences"],
  },
  {
    id: "enrollment",
    name: "选课",
    shortcuts: ["xk", "enrollment"],
    description: "查课、抢课与选课期间课表",
    category: "学习",
    target: "/study/enrollment",
    icon: FaClipboardList,
    keywords: ["xuanke", "qiangke", "course"],
  },
  {
    id: "academic",
    name: "学业完成查询",
    shortcuts: ["xy", "academic"],
    description: "培养方案、学分与课程完成情况",
    category: "学习",
    target: "/study/academic",
    icon: FaGraduationCap,
    keywords: ["xueye", "xuefen", "degree"],
  },
  {
    id: "grades",
    name: "成绩查询",
    shortcuts: ["cj", "grades"],
    description: "各学期课程成绩、学分与 GPA",
    category: "学习",
    target: "/study/grades",
    icon: FaChartLine,
    keywords: ["chengji", "gpa", "score", "grade"],
  },
  {
    id: "exams",
    name: "考试安排",
    shortcuts: ["ks", "exams"],
    description: "考试时间、考场与座位，可添加到系统日历",
    category: "学习",
    target: "/study/exams",
    icon: FaCalendarCheck,
    keywords: ["kaoshi", "exam", "schedule", "考试"],
  },
  {
    id: "evaluation",
    name: "教学评价",
    shortcuts: ["pj", "evaluation"],
    description: "学生评教、待评清单与一键完成",
    category: "学习",
    target: "/study/evaluation",
    icon: FaClipboardCheck,
    keywords: ["pingjiao", "评教", "evaluation"],
  },
  {
    id: "home",
    name: "首页",
    shortcuts: ["home", "sy"],
    description: "公告板与账户入口",
    category: "导航",
    target: "/",
    icon: FaCircleInfo,
    keywords: ["shouye", "workbench", "gongzuotai"],
  },
  {
    id: "study",
    name: "学习",
    shortcuts: ["xx", "study"],
    description: "课表、选课与计软相关功能",
    category: "导航",
    target: "/study",
    icon: FaGraduationCap,
    keywords: ["xuexi", "study"],
  },
  {
    id: "life",
    name: "生活",
    shortcuts: ["sh", "life"],
    description: "校园网、校园卡、电费与网费服务",
    category: "导航",
    target: "/life",
    icon: FaWallet,
    keywords: ["shenghuo", "life"],
  },
  {
    id: "about",
    name: "关于与更新",
    shortcuts: ["about", "gy"],
    description: "应用信息、更新频道与检查更新",
    category: "系统",
    target: "/settings?tab=about",
    icon: FaCircleInfo,
    keywords: ["guanyu", "gengxin", "version", "info"],
  },
  {
    id: "debug",
    name: "调试",
    shortcuts: ["debug", "log"],
    description: "查看日志与运行时诊断信息",
    category: "系统",
    target: "/settings?tab=debug",
    icon: FaBug,
    keywords: ["rizhi", "zhenduan", "tiaoshi"],
  },
];

export function filterCommands(
  query: string,
  commands: CommandItem[] = COMMAND_LIST,
): CommandItem[] {
  const normalized = query.trim().toLowerCase();
  if (!normalized) return commands;

  return commands
    .map((cmd) => {
      let score = 0;

      // Exact shortcut match gets highest priority
      if (cmd.shortcuts.some((s) => s.toLowerCase() === normalized)) {
        score += 100;
      } else if (cmd.shortcuts.some((s) => s.toLowerCase().startsWith(normalized))) {
        score += 60;
      } else if (cmd.shortcuts.some((s) => s.toLowerCase().includes(normalized))) {
        score += 30;
      }

      // Name match
      const nameLower = cmd.name.toLowerCase();
      if (nameLower === normalized) {
        score += 80;
      } else if (nameLower.startsWith(normalized)) {
        score += 50;
      } else if (nameLower.includes(normalized)) {
        score += 25;
      }

      // Description match
      if (cmd.description.toLowerCase().includes(normalized)) {
        score += 10;
      }

      // Keywords match
      if (cmd.keywords?.some((k) => k.toLowerCase().includes(normalized))) {
        score += 15;
      }

      return { cmd, score };
    })
    .filter((entry) => entry.score > 0)
    .sort((a, b) => b.score - a.score)
    .map((entry) => entry.cmd);
}
