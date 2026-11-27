import assert from "node:assert/strict";
import { writeFile } from "node:fs/promises";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { chromium } from "playwright";

const output = path.resolve("src-tauri/target/visual-qa");
const browser = await chromium.launch({ channel: "msedge", headless: true, args: ["--allow-file-access-from-files"] });
try {
  const page = await browser.newPage({ viewport: { width: 1360, height: 900 }, deviceScaleFactor: 1, reducedMotion: "reduce" });
  const failures = [];
  page.on("pageerror", (error) => failures.push(error.message));
  await page.goto(pathToFileURL(path.join(output,"visual.html")).href);
  await page.getByRole("heading",{name:"回归验收 · 中文报告与图表"}).waitFor();
  await page.screenshot({ path:path.join(output,"report-desktop.png"),fullPage:true });
  await page.getByRole("button",{name:"导出 PDF 报告"}).click();
  await page.waitForFunction(() => Boolean(window.__realmodelQa.save_pdf_report_dialog));
  const pdf = await page.evaluate(() => window.__realmodelQa.save_pdf_report_dialog);
  assert(pdf.pages.length >= 2, "完整概览应生成多页 PDF");
  assert(pdf.pages.every((p) => p.width_px === 1190 && p.height_px === 1684 && p.jpeg_base64.startsWith("data:image/jpeg;base64,")));
  await writeFile(path.join(output,"pages.json"),JSON.stringify(pdf.pages));
  for (const [index,payload] of pdf.pages.entries()) {
    await writeFile(path.join(output,`page-${index+1}.jpg`),Buffer.from(payload.jpeg_base64.split(",")[1],"base64"));
  }
  await page.getByRole("button",{name:"一图流分享长图 (PNG)"}).click();
  await page.waitForFunction(() => Boolean(window.__realmodelQa.save_png_card_dialog));
  const png = await page.evaluate(() => window.__realmodelQa.save_png_card_dialog.dataUrlOrB64);
  const bytes = Buffer.from(png.split(",")[1],"base64");
  assert(bytes.subarray(0,8).equals(Buffer.from([137,80,78,71,13,10,26,10])));
  await writeFile(path.join(output,"report-export.png"),bytes);
  await page.getByRole("button",{name:/\[p1\] 中文响应与工具证据 1/}).click();
  await page.getByText("采样参数与诊断 · 总输出预算耗尽",{exact:false}).click();
  await page.getByText("response.incomplete · max_output_tokens",{exact:true}).waitFor();
  await page.getByText("保留下来的部分答案",{exact:true}).waitFor();
  await page.getByText("第 1 次 · 预算 8192",{exact:false}).scrollIntoViewIfNeeded();
  await page.screenshot({path:path.join(output,"trace-diagnostics.png")});
  await page.getByRole("button",{name:"验收采样配置"}).click();
  await page.getByRole("button",{name:"DeepSeek 官方",exact:true}).click();
  await page.getByLabel("首次总输出预算").fill("16384");
  await page.getByLabel("思考模式").selectOption("enabled");
  await page.getByLabel("待测接口参数约定").selectOption("deep_seek");
  await page.getByText("思考与输出预算",{exact:true}).scrollIntoViewIfNeeded();
  await page.screenshot({path:path.join(output,"sampling-desktop.png")});
  await page.setViewportSize({width:412,height:915});
  await page.getByText("思考与输出预算",{exact:true}).scrollIntoViewIfNeeded();
  await page.screenshot({path:path.join(output,"sampling-mobile.png")});
  const fieldset=page.getByRole("group",{name:"思考与输出预算"});
  assert(await fieldset.evaluate(element=>element.scrollWidth<=element.clientWidth),"预算设置不应出现横向溢出");
  await page.setViewportSize({width:1360,height:900});
  await page.getByRole("button",{name:"验收基准资产"}).click();
  assert(await page.getByRole("button",{name:"免配以此基准测新渠道"}).first().isDisabled(),"旧版基准不能用于新裁决");
  await page.screenshot({path:path.join(output,"baseline-compatibility.png")});
  assert.deepEqual(failures,[]);
  console.log(`静态浏览器验收通过：${pdf.pages.length} 页 PDF、PNG、失败诊断、预算配置及旧基准兼容提示，无开发服务。`);
} finally { await browser.close(); }
