import { beforeEach, expect, it, vi } from "vitest";
import { toCanvas } from "html-to-image";
import { captureElementToA4PdfPages } from "../lib/pdfExport";

vi.mock("html-to-image", () => ({ toCanvas: vi.fn() }));
beforeEach(() => vi.restoreAllMocks());

function canvasContext(textured = false) {
  return { fillStyle:"",font:"",strokeStyle:"",lineWidth:1,fillRect:vi.fn(),drawImage:vi.fn(),fillText:vi.fn(),beginPath:vi.fn(),moveTo:vi.fn(),lineTo:vi.fn(),stroke:vi.fn(),
    measureText:vi.fn(() => ({width:40})), getImageData:vi.fn((_x:number,_y:number,width:number,height:number) => {
      const data = new Uint8ClampedArray(width*height*4);
      if (textured) for (let i=0;i<data.length;i++) data[i]=i%31;
      return {data};
    }) };
}

it.each([false,true])("长报告分为 A4 页面并保留页眉页脚，纹理背景=%s", async (textured) => {
  const context = canvasContext(textured);
  vi.mocked(toCanvas).mockResolvedValue({width:1102,height:4000} as HTMLCanvasElement);
  vi.spyOn(HTMLCanvasElement.prototype,"getContext").mockReturnValue(context as unknown as CanvasRenderingContext2D);
  vi.spyOn(HTMLCanvasElement.prototype,"toDataURL").mockReturnValue("data:image/jpeg;base64,/9j/2Q==");
  const pages = await captureElementToA4PdfPages(document.createElement("div"),"中文报告","页脚摘要");
  expect(pages.length).toBeGreaterThanOrEqual(3);
  expect(pages.every((p) => p.width_px===1190 && p.height_px===1684)).toBe(true);
  expect(context.fillText).toHaveBeenCalledWith("页脚摘要",44,1666);
  expect(context.getImageData).toHaveBeenCalled();
  const sourceSlices = context.drawImage.mock.calls.filter((args) => args.length===9);
  expect(sourceSlices.reduce((sum,args) => sum+Number(args[4]),0)).toBe(4000);
});

it("短报告只需一页，画布创建失败时报告明确错误", async () => {
  vi.mocked(toCanvas).mockResolvedValue({width:1102,height:600} as HTMLCanvasElement);
  const context = canvasContext();
  const get = vi.spyOn(HTMLCanvasElement.prototype,"getContext").mockReturnValue(context as unknown as CanvasRenderingContext2D);
  vi.spyOn(HTMLCanvasElement.prototype,"toDataURL").mockReturnValue("data:image/jpeg;base64,/9j/2Q==");
  expect(await captureElementToA4PdfPages(document.createElement("div"),"报告","摘要")).toHaveLength(1);
  expect(context.getImageData).not.toHaveBeenCalled();
  get.mockReturnValue(null);
  await expect(captureElementToA4PdfPages(document.createElement("div"),"报告","摘要")).rejects.toThrow("无法初始化");
});
