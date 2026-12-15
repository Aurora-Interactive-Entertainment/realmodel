import React, { useEffect, useRef } from "react";
import * as echarts from "echarts/core";
import { RadarChart, ScatterChart } from "echarts/charts";
import { GridComponent, LegendComponent, MarkLineComponent, RadarComponent, TooltipComponent } from "echarts/components";
import { CanvasRenderer } from "echarts/renderers";
import { escapeHtml } from "../../lib/security";
import {HIGH_SIMILARITY_THRESHOLD,LOW_SIMILARITY_THRESHOLD,isScoredProbe,probeDisplayTitle} from "../../lib/reportPresentation";

const HIGH_SIMILARITY_LABEL="较高相似度样本";
const LOW_SIMILARITY_LABEL="较低相似度或差异样本";
echarts.use([RadarChart, ScatterChart, GridComponent, LegendComponent, MarkLineComponent, RadarComponent, TooltipComponent, CanvasRenderer]);
import type { DimensionScore, ProbeComparisonItem } from "../../types";

interface RadarProps {
  dimensions: DimensionScore[];
}

export const DimensionRadarChart: React.FC<RadarProps> = ({ dimensions }) => {
  const containerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const active=dimensions.filter(d=>d.active);
    if (!containerRef.current || active.length<3) return;
    const chart = echarts.init(containerRef.current, undefined, {
      renderer: "canvas",
    });

    const indicators = active.map((d) => ({
      name: `${d.code} ${d.title.slice(0, 6)}`,
      max: 100,
    }));

    const officialEnvelope = active.map(d=>Number(d.official_self_baseline.toFixed(1)));
    const suspectValues = active.map((d) =>
      Number(d.calibrated_similarity.toFixed(1))
    );

    chart.setOption({
      animation: !(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false),
      backgroundColor: "transparent",
      tooltip: {
        trigger: "item",
        backgroundColor: "#0f172a",
        borderColor: "#334155",
        textStyle: { color: "#e2e8f0", fontSize: 12 },
      },
      legend: {
        bottom: 0,
        textStyle: { color: "#94a3b8", fontSize: 11 },
        data: ["官方锚点均值", "行为分"],
      },
      radar: {
        radius: "62%",
        center: ["50%", "46%"],
        indicator: indicators,
        axisName: {
          color: "#cbd5e1",
          fontSize: 11,
        },
        splitArea: {
          areaStyle: {
            color: ["rgba(15,23,42,0.4)", "rgba(30,41,59,0.25)"],
          },
        },
        splitLine: {
          lineStyle: { color: "rgba(71,85,105,0.45)" },
        },
        axisLine: {
          lineStyle: { color: "rgba(71,85,105,0.45)" },
        },
      },
      series: [
        {
          type: "radar",
          data: [
            {
              value: officialEnvelope,
              name: "官方锚点均值",
              itemStyle: { color: "#10b981" },
              symbol: "none",
              lineStyle: {
                color: "#10b981",
                type: "dashed",
                width: 1.5,
              },
              areaStyle: {
                color: "rgba(16, 185, 129, 0.06)",
              },
            },
            {
              value: suspectValues,
              name: "行为分",
              symbolSize: 6,
              itemStyle: { color: "#818cf8" },
              lineStyle: { color: "#6366f1", width: 2.3 },
              areaStyle: { color: "rgba(99, 102, 241, 0.28)" },
            },
          ],
        },
      ],
    });

    const onResize = () => chart.resize();
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      chart.dispose();
    };
  }, [dimensions]);

  if(dimensions.filter(d=>d.active).length<3)return <p className="py-12 text-sm text-slate-400">覆盖达标的维度不足，未生成雷达图。</p>;
  return <div ref={containerRef} className="w-full h-[290px]" />;
};

interface ScatterProps {
  probes: ProbeComparisonItem[];
}

export const DilutionScatterChart: React.FC<ScatterProps> = ({ probes }) => {
  const containerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!containerRef.current) return;
    const chart = echarts.init(containerRef.current, undefined, {
      renderer: "canvas",
    });

    const authenticPoints: Array<[number, number, string, string]> = [];
    const degradedPoints: Array<[number, number, string, string]> = [];

    for (const p of probes) {
      if(!isScoredProbe(p)||p.cluster_label==="unclassified")continue;
      const pt: [number, number, string, string] = [
        Math.round(p.suspect_trace.timing.ttft_ms),
        Number(p.calibrated_similarity.toFixed(1)),
        p.probe_id,
        probeDisplayTitle(p),
      ];
      if (
        p.cluster_label === "degraded_cluster" ||
        p.cluster_label === "outlier" ||
        p.calibrated_similarity < LOW_SIMILARITY_THRESHOLD
      ) {
        degradedPoints.push(pt);
      } else {
        authenticPoints.push(pt);
      }
    }

    chart.setOption({
      animation: !(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false),
      backgroundColor: "transparent",
      grid: { top: 26, right: 28, bottom: 72, left: 46 },
      tooltip: {
        trigger: "item",
        backgroundColor: "#0f172a",
        borderColor: "#334155",
        textStyle: { color: "#e2e8f0", fontSize: 12 },
        formatter: (params: { data: [number, number, string, string] }) => {
          const [ttft, sim, pid, title] = params.data;
          return `<div style="font-weight:700;margin-bottom:3px;">[${escapeHtml(pid)}] ${escapeHtml(title)}</div>
                  <div>行为分: <b>${sim}%</b></div>
                  <div>首字延迟 (TTFT): <b>${ttft} ms</b></div>`;
        },
      },
      legend: {
        bottom: 0,
        textStyle: { color: "#94a3b8", fontSize: 11 },
        data: [HIGH_SIMILARITY_LABEL,LOW_SIMILARITY_LABEL],
      },
      xAxis: {
        name: "TTFT (ms)",
        nameLocation: "middle",
        nameGap: 26,
        nameTextStyle: { color: "#94a3b8", fontSize: 11 },
        type: "value",
        splitLine: { lineStyle: { color: "rgba(51,65,85,0.35)" } },
        axisLabel: { color: "#94a3b8", fontSize: 11 },
      },
      yAxis: {
        name: "行为分 (%)",
        min: 0,
        max: 105,
        nameTextStyle: { color: "#94a3b8", fontSize: 11 },
        type: "value",
        splitLine: { lineStyle: { color: "rgba(51,65,85,0.35)" } },
        axisLabel: { color: "#94a3b8", fontSize: 11 },
      },
      series: [
        {
          name: HIGH_SIMILARITY_LABEL,
          type: "scatter",
          symbolSize: 10,
          itemStyle: {
            color: "#38bdf8",
            borderColor: "#0284c7",
            borderWidth: 1,
            opacity: 0.88,
          },
          data: authenticPoints,
          markLine: {
            silent: true,
            symbol: "none",
            lineStyle: { type: "dashed", width: 1 },
            data: [
              {
                yAxis: HIGH_SIMILARITY_THRESHOLD,
                lineStyle: { color: "rgba(16,185,129,0.55)" },
                label: {
                  formatter: `${HIGH_SIMILARITY_THRESHOLD}% 一致性参考线`,
                  position: "insideEndTop",
                  color: "#34d399",
                  fontSize: 10,
                },
              },
              {
                yAxis: LOW_SIMILARITY_THRESHOLD,
                lineStyle: { color: "rgba(244,63,94,0.55)" },
                label: {
                  formatter: `${LOW_SIMILARITY_THRESHOLD}% 差异参考线`,
                  position: "insideEndBottom",
                  color: "#fb7185",
                  fontSize: 10,
                },
              },
            ],
          },
        },
        {
          name: LOW_SIMILARITY_LABEL,
          type: "scatter",
          symbolSize: 11,
          itemStyle: {
            color: "#f97316",
            borderColor: "#ea580c",
            borderWidth: 1,
            opacity: 0.92,
          },
          data: degradedPoints,
        },
      ],
    });

    const onResize = () => chart.resize();
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      chart.dispose();
    };
  }, [probes]);

  return <div ref={containerRef} className="w-full h-[290px]" />;
};
