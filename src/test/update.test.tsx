import React from "react";
import {render,screen,fireEvent,waitFor} from "@testing-library/react";
import {beforeEach,it,expect,vi} from "vitest";
import {invoke} from "@tauri-apps/api/core";
import {AppUpdate} from "../components/AppUpdate";

vi.mock("@tauri-apps/api/core",()=>({invoke:vi.fn()}));
vi.mock("@tauri-apps/api/app",()=>({getVersion:async()=>"0.1.1"}));
const call=vi.mocked(invoke);
beforeEach(()=>call.mockReset());

it("空闲时自动准备更新，只有用户确认才重启",async()=>{
  call.mockResolvedValue("0.2.0");
  const view=render(<AppUpdate busy/>);
  expect(call).not.toHaveBeenCalled();
  view.rerender(<AppUpdate busy={false}/>);
  const restart=await screen.findByRole("button",{name:/重启.*0.2.0/});
  expect(call.mock.calls).toEqual([["prepare_app_update"]]);
  view.rerender(<AppUpdate busy/>);
  expect((restart as HTMLButtonElement).disabled).toBe(true);
  view.rerender(<AppUpdate busy={false}/>);
  fireEvent.click(await screen.findByRole("button",{name:/重启.*0.2.0/}));
  await waitFor(()=>expect(call).toHaveBeenCalledWith("restart_for_update"));
});

it("网络错误可重试，已是最新版时仍可手动检查",async()=>{
  call.mockRejectedValueOnce("无法连接 GitHub").mockResolvedValue(null);
  render(<AppUpdate busy={false}/>);
  fireEvent.click(await screen.findByRole("button",{name:/重试/}));
  fireEvent.click(await screen.findByRole("button",{name:/检查更新/}));
  await waitFor(()=>expect(call).toHaveBeenCalledTimes(3));
  expect(screen.getByText("v0.1.1")).toBeTruthy();
});

it("安装失败保留可重试的操作",async()=>{
  call.mockResolvedValueOnce("0.2.0").mockRejectedValueOnce("权限不足");
  render(<AppUpdate busy={false}/>);
  fireEvent.click(await screen.findByRole("button",{name:/重启.*0.2.0/}));
  expect(await screen.findByText("权限不足")).toBeTruthy();
  expect(screen.getByRole("button",{name:/重启.*0.2.0/})).toBeTruthy();
});
