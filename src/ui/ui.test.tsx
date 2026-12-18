/** @vitest-environment jsdom */
import "../test-setup-element-internals";
import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Switch } from "material/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { afterEach, describe, expect, it, vi } from "vite-plus/test";
import {
  Avatar,
  Banner,
  DebugCard,
  Disclosure,
  Kbd,
  NumberField,
  Pagination,
  resetToasts,
  SettingList,
  SettingRow,
  Table,
  toast,
} from "./index";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

afterEach(() => cleanup());

describe("Banner", () => {
  it("uses alert role for danger", () => {
    render(
      <Banner status="danger">
        <Banner.Title>出错</Banner.Title>
        <Banner.Description>详情</Banner.Description>
      </Banner>,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("出错");
  });

  it("uses status role otherwise", () => {
    render(
      <Banner status="success">
        <Banner.Title>成功</Banner.Title>
      </Banner>,
    );
    expect(screen.getByRole("status")).toHaveTextContent("成功");
  });

  it("applies the status palette class", () => {
    const { container } = render(
      <>
        <Banner status="warning">W</Banner>
        <Banner status="accent">A</Banner>
        <Banner>D</Banner>
      </>,
    );
    const banners = Array.from(container.querySelectorAll(".banner"));
    expect(banners[0]).toHaveClass("banner-warning");
    expect(banners[1]).toHaveClass("banner-accent");
    expect(banners[2]).toHaveClass("banner-default");
  });
});

describe("Table", () => {
  it("renders a real table with header cells", () => {
    render(
      <Table.ScrollContainer>
        <Table.Content aria-label="成绩">
          <Table.Header>
            <Table.Column>课程</Table.Column>
            <Table.Column>分数</Table.Column>
          </Table.Header>
          <Table.Body>
            <Table.Row>
              <Table.Cell>高数</Table.Cell>
              <Table.Cell>95</Table.Cell>
            </Table.Row>
          </Table.Body>
        </Table.Content>
      </Table.ScrollContainer>,
    );
    const table = screen.getByRole("grid", { name: "成绩" });
    expect(table).toBeInTheDocument();
    expect(screen.getAllByRole("columnheader")).toHaveLength(2);
    expect(screen.getAllByRole("cell")).toHaveLength(2);
    expect(screen.getByText("高数")).toBeInTheDocument();
  });

  it("makes clickable rows keyboard accessible", () => {
    const onClick = vi.fn();
    render(
      <Table.Content aria-label="列表">
        <Table.Body>
          <Table.Row onClick={onClick}>
            <Table.Cell>可点击</Table.Cell>
          </Table.Row>
        </Table.Body>
      </Table.Content>,
    );
    const row = screen.getByRole("row");
    expect(row).toHaveAttribute("tabindex", "0");
  });
});

describe("Disclosure", () => {
  it("hides the panel until expanded", () => {
    render(<Disclosure title="更多">隐藏内容</Disclosure>);
    // 收起时不渲染面板内容：面板里常放表格等
    // 重内容，留在无障碍树里会让读屏读到不可见内容。
    expect(screen.queryByText("隐藏内容")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /更多/ })).toHaveAttribute("aria-expanded", "false");
  });

  it("shows content when defaultOpen", () => {
    render(
      <Disclosure title="更多" defaultOpen>
        隐藏内容
      </Disclosure>,
    );
    expect(screen.getByText("隐藏内容")).toBeInTheDocument();
  });
});

describe("Avatar", () => {
  it("renders a fallback with an accessible name", () => {
    render(<Avatar aria-label="张三" fallback="张" />);
    expect(screen.getByRole("img", { name: "张三" })).toBeInTheDocument();
    expect(screen.getByText("张")).toBeInTheDocument();
  });
});

describe("Kbd", () => {
  it("renders a kbd element", () => {
    const { container } = render(<Kbd>P</Kbd>);
    expect(container.querySelector("kbd")).toHaveTextContent("P");
  });
});

describe("Pagination", () => {
  it("is hidden for a single page", () => {
    const { container } = render(<Pagination page={1} total={1} onChange={() => {}} />);
    expect(container.querySelector(".pagination")).toBeNull();
  });

  it("disables the previous button on the first page", () => {
    render(<Pagination page={1} total={3} onChange={() => {}} />);
    expect(screen.getByRole("button", { name: "上一页" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "下一页" })).toBeEnabled();
  });
});

describe("NumberField", () => {
  it("clamps to the range", () => {
    const onCommit = vi.fn();
    render(
      <NumberField value={1} minValue={1} maxValue={5} onCommit={onCommit}>
        <NumberField.Group>
          <NumberField.DecrementButton />
          <NumberField.Input />
          <NumberField.IncrementButton />
        </NumberField.Group>
      </NumberField>,
    );
    // 已到下限：减号禁用，加号可用。
    expect(screen.getByRole("button", { name: "减少" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "增加" })).toBeEnabled();
    screen.getByRole("button", { name: "增加" }).click();
    expect(onCommit).toHaveBeenCalledWith(2);
  });

  it("keeps typing unclamped and commits on blur", () => {
    const onCommit = vi.fn();
    render(
      <NumberField value={10} minValue={1} maxValue={99} step={1} onCommit={onCommit}>
        <NumberField.Group>
          <NumberField.Input />
        </NumberField.Group>
      </NumberField>,
    );
    const input = document.querySelector(".number-stepper-input") as HTMLInputElement;
    // 键入中间值 1 也会上报（不做每键钳制），最终提交时才钳制。
    fireEvent.input(input, { target: { value: "1" } });
    fireEvent.blur(input, { target: { value: "999" } });
    expect(onCommit).toHaveBeenLastCalledWith(99);
  });
});

describe("SettingRow", () => {
  it("keeps the control's own accessible name unambiguous", () => {
    render(
      <SettingList>
        <SettingRow title="自动同步" description="只同步白名单内容">
          <Switch aria-label="开启自动同步" />
        </SettingRow>
      </SettingList>,
    );
    // 行不加同名分组：按标签查询只命中控件本身。
    expect(screen.getAllByLabelText("开启自动同步")).toHaveLength(1);
    expect(screen.getByText("自动同步")).toBeInTheDocument();
    expect(screen.getByText("只同步白名单内容")).toBeInTheDocument();
  });

  it("keeps the icon out of the accessibility tree", () => {
    render(
      <SettingRow icon={<span data-testid="row-icon">i</span>} title="外观">
        <button type="button">更改</button>
      </SettingRow>,
    );
    const icon = screen.getByTestId("row-icon");
    expect(icon.closest("[aria-hidden='true']")).not.toBeNull();
  });

  it("omits the description paragraph when none is given", () => {
    const { container } = render(<SettingRow title="仅有标题" />);
    expect(container.querySelector(".setting-row-description")).toBeNull();
    expect(container.querySelector(".setting-row-control")).toBeNull();
  });
});

describe("toast", () => {
  it("exposes the notification methods", () => {
    for (const method of ["success", "danger", "warning", "info", "default", "clear"] as const) {
      expect(typeof toast[method]).toBe("function");
    }
  });

  it("can be spied on for notifications", () => {
    const spy = vi.spyOn(toast, "success");
    toast.success("已保存");
    expect(spy).toHaveBeenCalledWith("已保存");
    spy.mockRestore();
  });

  it("renders a native snackbar with the message and description", () => {
    toast.success("已保存", { description: "共 3 项" });
    const host = document.querySelector("m-snackbar")!;
    expect(host).not.toBeNull();
    expect(host.classList.contains("app-snackbar")).toBe(true);
    // 正文由 Snackbar 自己在 top layer 的表面上渲染，宿主只承载配置属性。
    expect(host.getAttribute("message")).toBe("已保存 · 共 3 项");
    expect(document.querySelector(".mtrl-snackbar__text")?.textContent).toBe("已保存 · 共 3 项");
  });

  it("announces errors as an alert and the rest politely", () => {
    const lastSurface = () => {
      const found = document.querySelectorAll(".mtrl-snackbar");
      return found[found.length - 1];
    };

    toast.danger("保存失败");
    expect(lastSurface().getAttribute("role")).toBe("alert");

    resetToasts();
    toast.info("已同步");
    const info = lastSurface();
    expect(info.getAttribute("role")).toBeNull();
    expect(info.getAttribute("aria-live")).toBe("polite");
  });
});

describe("DebugCard", () => {
  it("renders warning-tinted debug container when debug mode is enabled", async () => {
    vi.mocked(invoke).mockResolvedValueOnce({ enabled: true, logCount: 0 });
    vi.mocked(listen).mockResolvedValueOnce(() => {});
    const { container } = render(
      <DebugCard title="原始响应">
        <pre>{`{"saved": true}`}</pre>
      </DebugCard>,
    );
    expect(await screen.findByText("原始响应")).toBeInTheDocument();
    const card = container.querySelector("[data-debug-card]");
    expect(card).toBeTruthy();
    expect(card).toHaveClass("border-warning/40", "bg-warning-soft");
    expect(screen.getByText("调试选项")).toBeInTheDocument();
    expect(screen.getByText('{"saved": true}')).toBeInTheDocument();
  });

  it("hides content when debug mode is disabled", async () => {
    vi.mocked(invoke).mockResolvedValueOnce({ enabled: false, logCount: 0 });
    vi.mocked(listen).mockResolvedValueOnce(() => {});
    render(
      <DebugCard title="原始响应">
        <pre>不显示</pre>
      </DebugCard>,
    );
    await Promise.resolve();
    expect(screen.queryByText("原始响应")).not.toBeInTheDocument();
    expect(screen.queryByText("不显示")).not.toBeInTheDocument();
  });
});
