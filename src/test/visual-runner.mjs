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
  assert.deepEqual(failures,[]);
  console.log(`静态浏览器验收通过：${pdf.pages.length} 页 PDF 图像及 PNG 导出，无开发服务。`);
} finally { await browser.close(); }
