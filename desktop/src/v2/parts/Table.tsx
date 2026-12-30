// A sortable table. While the pointer or the keyboard is in it, rows keep their places (values still
// update), so a row can be clicked in a list that changes every two seconds. Unknown values sort last.
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { NA, NA_LONG } from "./fmt";

export interface Column<R> {
  key: string;
  label: string;
  /** what the column sorts by; null = not available */
  value: (row: R) => number | string | null;
  /** what is shown; default: the value. Not called for a null value unless `always` */
  render?: (row: R) => ReactNode;
  always?: boolean;
  /** default: right for numbers */
  align?: "left" | "right";
  /** explains the column (tooltip on its header) */
  title?: string;
  /** any CSS width; the first column takes what is left */
  width?: string;
  sortable?: boolean;
}
export interface Sort {
  key: string;
  dir: "asc" | "desc";
}
export interface TableProps<R> {
  /** accessible name */
  label: string;
  rows: R[];
  rowKey: (row: R) => string;
  columns: Column<R>[];
  /** changing it (by value) sorts again */
  defaultSort: Sort;
  onRow?: (row: R) => void;
  selected?: string | null;
  /** makes the rows a tree: the key of the row's parent, or null */
  parent?: (row: R) => string | null;
  /** scrolls inside this height, with the header kept in view */
  maxHeight?: number | string;
  /** show this many, with a button for the rest */
  limit?: number;
  empty?: ReactNode;
}

export function Table<R>({ label, rows, rowKey, columns, defaultSort, onRow, selected, parent, maxHeight, limit, empty }: TableProps<R>) {
  const [sort, setSort] = useState(defaultSort);
  const [all, setAll] = useState(false);
  const [held, setHeld] = useState(false);
  const [active, setActive] = useState<string | null>(null);
  const body = useRef<HTMLTableSectionElement>(null);
  const order = useRef<string[]>([]);
  const orderSort = useRef("");
  useEffect(() => setSort(defaultSort), [defaultSort.key, defaultSort.dir]);

  const sorted = useMemo(() => {
    const col = columns.find((c) => c.key === sort.key) ?? columns[0];
    const sign = sort.dir === "asc" ? 1 : -1;
    const val = new Map(rows.map((r) => [r, col.value(r)]));
    const cmp = (a: R, b: R) => {
      const x = val.get(a) ?? null, y = val.get(b) ?? null;
      if (x === null || y === null) return x === y ? 0 : x === null ? 1 : -1;
      return sign * (typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y), undefined, { numeric: true, sensitivity: "base" }));
    };
    const id = `${sort.key} ${sort.dir}`;
    let list: R[];
    if (held && orderSort.current === id) {
      const at = new Map(order.current.map((k, i) => [k, i]));
      list = [...rows].sort((a, b) => (at.get(rowKey(a)) ?? Infinity) - (at.get(rowKey(b)) ?? Infinity) || cmp(a, b) || 0);
    } else list = [...rows].sort(cmp);
    order.current = list.map(rowKey);
    orderSort.current = id;
    if (!parent) return list.map((row) => ({ row, depth: 0 }));
    const keys = new Set(order.current);
    const kids = new Map<string | null, R[]>();
    for (const r of list) {
      const q = parent(r);
      const k = q != null && keys.has(q) && q !== rowKey(r) ? q : null;
      if (!kids.has(k)) kids.set(k, []);
      kids.get(k)!.push(r);
    }
    const out: { row: R; depth: number }[] = [];
    const seen = new Set<string>();
    const walk = (r: R, depth: number) => {
      if (seen.has(rowKey(r))) return;
      seen.add(rowKey(r));
      out.push({ row: r, depth });
      kids.get(rowKey(r))?.forEach((c) => walk(c, depth + 1));
    };
    kids.get(null)?.forEach((r) => walk(r, 0));
    list.forEach((r) => walk(r, 0)); // a loop of parents: still shown
    return out;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rows, columns, sort, held]);

  if (rows.length === 0 && empty) return <>{empty}</>;
  const shown = limit && !all ? sorted.slice(0, limit) : sorted;
  const nums = new Set(columns.filter((c) => c.align === "right" || (!c.align && rows.some((r) => typeof c.value(r) === "number"))));
  const numeric = (c: Column<R>) => nums.has(c);
  const current = active != null && shown.some((s) => rowKey(s.row) === active) ? active : shown.length ? rowKey(shown[0].row) : null;
  const onKey = (e: KeyboardEvent, i: number, row: R) => {
    if (e.target !== e.currentTarget) return;
    const n = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: shown.length - 1, PageDown: i + 10, PageUp: i - 10 }[e.key];
    if (n !== undefined) {
      const el = body.current!.children[Math.max(0, Math.min(shown.length - 1, n))] as HTMLElement;
      el?.focus();
    } else if (e.key === "Enter" || e.key === " ") onRow?.(row);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  return (
    <div className="v2-table-wrap">
      <div
        className="v2-table-scroll"
        style={{ maxHeight }}
        onPointerEnter={() => setHeld(true)}
        onPointerLeave={(e) => setHeld(e.currentTarget.contains(document.activeElement) && document.activeElement!.matches(":focus-visible"))}
        onFocus={(e) => e.target.matches(":focus-visible") && setHeld(true)}
        onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && setHeld(e.currentTarget.matches(":hover"))}
      >
        <table className="v2-table" aria-label={label}>
          <thead>
            <tr>
              {columns.map((c) => {
                const on = sort.key === c.key;
                return (
                  <th key={c.key} scope="col" data-num={numeric(c) || undefined} style={{ width: c.width }} aria-sort={on ? (sort.dir === "asc" ? "ascending" : "descending") : undefined}>
                    {c.sortable === false ? (
                      <span title={c.title}>{c.label}</span>
                    ) : (
                      <button title={c.title} onClick={() => setSort({ key: c.key, dir: on ? (sort.dir === "asc" ? "desc" : "asc") : numeric(c) ? "desc" : "asc" })}>
                        {c.label}
                        {(on || numeric(c)) && <i aria-hidden="true">{on && sort.dir === "asc" ? "▲" : "▼"}</i>}
                      </button>
                    )}
                  </th>
                );
              })}
            </tr>
          </thead>
          <tbody ref={body}>
            {shown.map(({ row, depth }, i) => {
              const k = rowKey(row);
              return (
                <tr
                  key={k}
                  data-click={onRow ? "" : undefined}
                  aria-selected={selected === undefined ? undefined : selected === k}
                  tabIndex={k === current ? 0 : -1}
                  onFocus={() => setActive(k)}
                  onKeyDown={(e) => onKey(e, i, row)}
                  onClick={onRow && (() => onRow(row))}
                >
                  {columns.map((c, j) => {
                    const v = c.value(row);
                    return (
                      <td key={c.key} data-num={numeric(c) || undefined} data-sorted={c.key === sort.key || undefined} style={j === 0 && depth ? { paddingLeft: `${0.4 + Math.min(depth, 8) * 0.9}em` } : undefined}>
                        {v === null && !c.always ? (
                          <span className="v2-na" title={NA_LONG}>
                            {NA}
                          </span>
                        ) : c.render ? (
                          c.render(row)
                        ) : (
                          v
                        )}
                      </td>
                    );
                  })}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {limit !== undefined && sorted.length > limit && (
        <button className="v2-link" onClick={() => setAll(!all)}>
          {all ? `Show the first ${limit}` : `Show all ${sorted.length}`}
        </button>
      )}
    </div>
  );
}
