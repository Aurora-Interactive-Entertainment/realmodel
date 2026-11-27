import { toCanvas } from "html-to-image";

export interface PdfPagePayload {
  width_px: number;
  height_px: number;
  jpeg_base64: string;
}

const A4_WIDTH_PX = 1190; // 2x Retina A4 (595pt * 2)
const A4_HEIGHT_PX = 1684; // 2x Retina A4 (842pt * 2)
const MARGIN_X = 44;
const HEADER_H = 64;
const FOOTER_H = 56;
const CONTENT_W = A4_WIDTH_PX - MARGIN_X * 2;
const MAX_CONTENT_H = A4_HEIGHT_PX - HEADER_H - FOOTER_H;

/**
 * Captures a forensic report DOM container at 2x DPI and slices it into
 * multi-page A4 JPEG payloads using row-variance scanning to avoid cutting text lines.
 */
export async function captureElementToA4PdfPages(
  element: HTMLElement,
  reportTitle: string,
  footerSummary: string
): Promise<PdfPagePayload[]> {
  const rawCanvas = await toCanvas(element, {
    pixelRatio: 2,
    backgroundColor: "#070b14",
    cacheBust: true,
  });

  // Normalize captured canvas width to CONTENT_W so slice math is 1:1 in A4 pixel space
  const scale = CONTENT_W / Math.max(1, rawCanvas.width);
  const scaledHeight = Math.max(1, Math.round(rawCanvas.height * scale));

  const normCanvas = document.createElement("canvas");
  normCanvas.width = CONTENT_W;
  normCanvas.height = scaledHeight;
  const normCtx = normCanvas.getContext("2d", { willReadFrequently: true });
  if (!normCtx) {
    throw new Error("无法初始化 PDF 离屏渲染画布");
  }
  normCtx.fillStyle = "#070b14";
  normCtx.fillRect(0, 0, CONTENT_W, scaledHeight);
  normCtx.drawImage(rawCanvas, 0, 0, CONTENT_W, scaledHeight);

  // Compute safe horizontal slice ranges [startY, endY]
  const slices: Array<[number, number]> = [];
  let curY = 0;
  while (curY < scaledHeight) {
    const remaining = scaledHeight - curY;
    if (remaining <= MAX_CONTENT_H) {
      slices.push([curY, scaledHeight]);
      break;
    }
    const targetEnd = curY + MAX_CONTENT_H;
    const safeEnd = findSafeHorizontalBreak(normCtx, CONTENT_W, curY, targetEnd);
    slices.push([curY, safeEnd]);
    curY = safeEnd;
  }

  const totalPages = slices.length;
  const pages: PdfPagePayload[] = [];

  for (let i = 0; i < totalPages; i++) {
    const [sy, ey] = slices[i];
    const sliceH = Math.max(1, ey - sy);

    const pageCanvas = document.createElement("canvas");
    pageCanvas.width = A4_WIDTH_PX;
    pageCanvas.height = A4_HEIGHT_PX;
    const ctx = pageCanvas.getContext("2d");
    if (!ctx) continue;

    // Dark forensic page background
    ctx.fillStyle = "#070b14";
    ctx.fillRect(0, 0, A4_WIDTH_PX, A4_HEIGHT_PX);

    // Subtle Header
    ctx.fillStyle = "#94a3b8";
    ctx.font =
      '600 18px -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif';
    ctx.fillText(
      `RealModel 大模型同源验真报告 · ${reportTitle.slice(0, 42)}`,
      MARGIN_X,
      38
    );
    ctx.strokeStyle = "#1e293b";
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(MARGIN_X, HEADER_H - 12);
    ctx.lineTo(A4_WIDTH_PX - MARGIN_X, HEADER_H - 12);
    ctx.stroke();

    // Draw sliced report body
    ctx.drawImage(
      normCanvas,
      0,
      sy,
      CONTENT_W,
      sliceH,
      MARGIN_X,
      HEADER_H,
      CONTENT_W,
      sliceH
    );

    // Subtle Footer
    const footerLineY = A4_HEIGHT_PX - FOOTER_H + 12;
    ctx.strokeStyle = "#1e293b";
    ctx.beginPath();
    ctx.moveTo(MARGIN_X, footerLineY);
    ctx.lineTo(A4_WIDTH_PX - MARGIN_X, footerLineY);
    ctx.stroke();

    ctx.fillStyle = "#64748b";
    ctx.font =
      '500 16px -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif';
    ctx.fillText(footerSummary, MARGIN_X, A4_HEIGHT_PX - 18);

    const pageTag = `第 ${i + 1} / ${totalPages} 页`;
    const tagMetrics = ctx.measureText(pageTag);
    ctx.fillText(
      pageTag,
      A4_WIDTH_PX - MARGIN_X - tagMetrics.width,
      A4_HEIGHT_PX - 18
    );

    const jpegDataUrl = pageCanvas.toDataURL("image/jpeg", 0.94);
    pages.push({
      width_px: A4_WIDTH_PX,
      height_px: A4_HEIGHT_PX,
      jpeg_base64: jpegDataUrl,
    });
  }

  return pages;
}

/**
 * Scans up to 220px above targetEnd to find the flattest horizontal line (card gap or padding)
 * so text rows and chart labels are never sliced in half across A4 page breaks.
 */
function findSafeHorizontalBreak(
  ctx: CanvasRenderingContext2D,
  width: number,
  startY: number,
  targetEnd: number
): number {
  const searchWindow = Math.min(220, Math.floor((targetEnd - startY) * 0.35));
  if (searchWindow <= 10) return targetEnd;

  const scanTop = targetEnd - searchWindow;
  const imgData = ctx.getImageData(0, scanTop, width, searchWindow).data;

  let bestRowOffset = searchWindow - 1;
  let lowestScore = Number.POSITIVE_INFINITY;

  // Sample every 4th horizontal pixel for speed
  for (let row = searchWindow - 1; row >= 0; row--) {
    const rowBase = row * width * 4;
    let diffSum = 0;
    let prevR = imgData[rowBase];
    let prevG = imgData[rowBase + 1];
    let prevB = imgData[rowBase + 2];

    for (let x = 4; x < width; x += 4) {
      const idx = rowBase + x * 4;
      const r = imgData[idx];
      const g = imgData[idx + 1];
      const b = imgData[idx + 2];
      diffSum += Math.abs(r - prevR) + Math.abs(g - prevG) + Math.abs(b - prevB);
      prevR = r;
      prevG = g;
      prevB = b;
    }

    // Slight preference for breaking closer to targetEnd unless a much cleaner gap exists above
    const distancePenalty = (searchWindow - row) * 1.2;
    const score = diffSum + distancePenalty;
    if (diffSum === 0) {
      return scanTop + row;
    }
    if (score < lowestScore) {
      lowestScore = score;
      bestRowOffset = row;
    }
  }

  return scanTop + bestRowOffset;
}
