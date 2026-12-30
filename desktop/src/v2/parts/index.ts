// Shared parts of the V2 views. Root element of a view: <div className="v2">.
import "./v2.css";
export { TimeChart, chartStats, type TimeChartProps } from "./TimeChart";
export type { Series, Range } from "./chart";
export { Table, type Column, type Sort, type TableProps } from "./Table";
export { BarRow, Empty, Evidence, Facts, Gauge, Segments, Val, type GaugeProps } from "./bits";
export * from "./fmt";
export { fmtBits } from "../deck/units";
