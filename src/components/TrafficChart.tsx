import { useId } from "react";
import type { TrafficSample } from "../lib/types";
import { formatSpeed } from "../lib/utils";

function smoothPath(points: Array<[number, number]>): string {
  if (points.length === 0) return "";
  if (points.length === 1) return `M ${points[0][0]} ${points[0][1]}`;
  let path = `M ${points[0][0]} ${points[0][1]}`;
  for (let index = 0; index < points.length - 1; index += 1) {
    const [x0, y0] = points[index];
    const [x1, y1] = points[index + 1];
    const midX = (x0 + x1) / 2;
    path += ` C ${midX} ${y0}, ${midX} ${y1}, ${x1} ${y1}`;
  }
  return path;
}

export function TrafficChart({
  samples,
  height = 168,
}: {
  samples: TrafficSample[];
  height?: number;
}) {
  const id = useId().replace(/:/g, "");
  const width = 720;
  const top = 12;
  const bottom = 8;
  const usableHeight = height - top - bottom;
  const paddedDown = [
    ...Array.from({ length: Math.max(0, 60 - samples.length) }, () => 0),
    ...samples.map((sample) => sample.down),
  ].slice(-60);
  const paddedUp = [
    ...Array.from({ length: Math.max(0, 60 - samples.length) }, () => 0),
    ...samples.map((sample) => sample.up),
  ].slice(-60);
  const peak = Math.max(300_000, ...paddedDown, ...paddedUp) * 1.12;
  const toPoints = (values: number[]): Array<[number, number]> =>
    values.map((value, index) => [
      (index / Math.max(1, values.length - 1)) * width,
      top + usableHeight - (value / peak) * usableHeight,
    ]);
  const downPoints = toPoints(paddedDown);
  const upPoints = toPoints(paddedUp);
  const downLine = smoothPath(downPoints);
  const upLine = smoothPath(upPoints);
  const downArea = `${downLine} L ${width} ${height - bottom} L 0 ${height - bottom} Z`;
  const upArea = `${upLine} L ${width} ${height - bottom} L 0 ${height - bottom} Z`;
  const hasData = samples.length > 1;

  return (
    <div className="traffic-chart" style={{ height }}>
      <svg
        viewBox={`0 0 ${width} ${height}`}
        preserveAspectRatio="none"
        role="img"
        aria-label="最近六十秒的上行与下行速率"
      >
        <defs>
          <linearGradient id={`down-${id}`} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="var(--chart-down)" stopOpacity="0.28" />
            <stop offset="100%" stopColor="var(--chart-down)" stopOpacity="0" />
          </linearGradient>
          <linearGradient id={`up-${id}`} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="var(--chart-up)" stopOpacity="0.18" />
            <stop offset="100%" stopColor="var(--chart-up)" stopOpacity="0" />
          </linearGradient>
        </defs>
        {[0.25, 0.5, 0.75].map((fraction) => (
          <line
            key={fraction}
            x1="0"
            x2={width}
            y1={top + usableHeight * fraction}
            y2={top + usableHeight * fraction}
            className="chart-gridline"
          />
        ))}
        {hasData && (
          <>
            <path d={downArea} fill={`url(#down-${id})`} />
            <path d={upArea} fill={`url(#up-${id})`} />
            <path
              d={upLine}
              className="chart-line chart-line-up"
              vectorEffect="non-scaling-stroke"
              fill="none"
            />
            <path
              d={downLine}
              className="chart-line chart-line-down"
              vectorEffect="non-scaling-stroke"
              fill="none"
            />
          </>
        )}
      </svg>
      <div className="chart-end-labels">
        <span style={{ color: "var(--chart-down)" }}>↓ {formatSpeed(samples.at(-1)?.down ?? 0)}</span>
        <span style={{ color: "var(--chart-up)" }}>↑ {formatSpeed(samples.at(-1)?.up ?? 0)}</span>
      </div>
      {!hasData && <div className="chart-empty">等待流量数据</div>}
    </div>
  );
}
