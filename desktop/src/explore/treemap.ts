// Squarified treemap (Bruls, Huizing, van Wijk 2000): tiles as close to square as the shares allow,
// placed in the order given (largest first), so a tile moves little when values change slightly.
export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

function worst(row: number[], side: number): number {
  const s = row.reduce((a, b) => a + b, 0);
  const max = Math.max(...row);
  const min = Math.min(...row);
  return Math.max((side * side * max) / (s * s), (s * s) / (side * side * min));
}

export function squarify<T extends { v: number }>(items: T[], r: Rect): (T & Rect)[] {
  const list = items.filter((i) => i.v > 0).sort((a, b) => b.v - a.v);
  const total = list.reduce((a, b) => a + b.v, 0);
  if (!total || r.w <= 0 || r.h <= 0) return [];
  const k = (r.w * r.h) / total;
  const out: (T & Rect)[] = [];
  let rect = { ...r };
  let i = 0;
  while (i < list.length) {
    const side = Math.min(rect.w, rect.h);
    const row: T[] = [list[i]];
    let areas = [list[i].v * k];
    i++;
    while (i < list.length) {
      const next = [...areas, list[i].v * k];
      if (worst(next, side) > worst(areas, side)) break;
      areas = next;
      row.push(list[i]);
      i++;
    }
    const sum = areas.reduce((a, b) => a + b, 0);
    if (rect.w >= rect.h) {
      const w = sum / rect.h;
      let y = rect.y;
      row.forEach((it, j) => {
        const h = areas[j] / w;
        out.push({ ...it, x: rect.x, y, w, h });
        y += h;
      });
      rect = { x: rect.x + w, y: rect.y, w: rect.w - w, h: rect.h };
    } else {
      const h = sum / rect.w;
      let x = rect.x;
      row.forEach((it, j) => {
        const w = areas[j] / h;
        out.push({ ...it, x, y: rect.y, w, h });
        x += w;
      });
      rect = { x: rect.x, y: rect.y + h, w: rect.w, h: rect.h - h };
    }
  }
  return out;
}
