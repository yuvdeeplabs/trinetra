// SYNTHETIC 14-day per-minute history for the Spectrum prototype (layout and pattern review only).
// Shape follows pulse_overview's OverviewBin (per-minute rows the backend already keeps for 14 days)
// plus network throughput and AI activity, which history.sqlite and ai.sqlite already hold.
// Scenarios: workdays with builds, gaming evenings, local AI sessions, two nights powered off,
// a network incident and an overheating episode. Never shown without a "synthetic" label.
export interface Bin {
  t: number;
  cpu: number | null;
  aiCpu: number | null;
  mem: number | null;
  gpu: number | null;
  temp: number | null;
  power: number | null;
  rtt: number | null;
  loss: number | null;
  down: number | null;
  up: number | null;
  ai: number | null;
}

export const MEM_TOTAL = 15_579;
export const POWER_LIMIT = 55;

function rng(seed: number) {
  let s = seed >>> 0;
  return () => ((s = (s * 1664525 + 1013904223) >>> 0) / 2 ** 32);
}

export function synthHistory(now: number, days = 14): Bin[] {
  const r = rng(7);
  const n = (a: number) => (r() - 0.5) * 2 * a;
  const start = new Date(now);
  start.setHours(0, 0, 0, 0);
  const t0 = start.getTime() - (days - 1) * 86_400_000;
  const end = Math.floor(now / 60_000) * 60_000;
  const out: Bin[] = [];
  let temp = 48;
  let burst = 0;
  for (let t = t0; t <= end; t += 60_000) {
    const d = Math.floor((t - t0) / 86_400_000);
    const h = new Date(t).getHours() + new Date(t).getMinutes() / 60;
    const weekend = [5, 6, 12, 13].includes(d);
    const off = (d === 3 || d === 9) && (h < 9.5 || h > 23.5);
    const asleep = h < 7.5 || h > 23.8;
    if (off) {
      out.push({ t, cpu: null, aiCpu: null, mem: null, gpu: null, temp: null, power: null, rtt: null, loss: null, down: null, up: null, ai: null });
      continue;
    }
    const gaming = (h >= 20 && h < 23 && [0, 2, 4, 5, 8, 11, 12].includes(d)) || (weekend && h >= 14 && h < 17.5);
    const work = !weekend && h >= 9 && h < 18;
    const aiSession = (d % 3 === 1 && h >= 10.5 && h < 11.4) || (d === 7 && h >= 15 && h < 16.6) || (d === days - 1 && h >= 13 && h < 13.6) || (d === 10 && h >= 21 && h < 22);
    const incident = d === 6 && h >= 14 && h < 14.25;
    const hot = d === 11 && h >= 21.2 && h < 21.65;
    if (work && r() < 0.012) burst = 4 + Math.floor(r() * 9);
    let cpu = asleep ? 2 + n(1) : work ? 9 + n(4) : 5 + n(2);
    let gpu = asleep ? 0.5 : 2 + n(1.5);
    let power = 4 + n(0.6);
    let mem = asleep ? 7200 : work ? 10_300 + n(500) : 8600 + n(300);
    let down = asleep ? 2e3 : work ? 90e3 + r() * 300e3 : 40e3 + r() * 80e3;
    let up = down * 0.15;
    let aiCpu = 0.2;
    let ai = 0;
    if (burst > 0) {
      burst--;
      cpu = 55 + n(25);
      mem += 1800;
    }
    if (gaming) {
      gpu = 88 + n(8);
      cpu = Math.max(cpu, 30 + n(8));
      power = 50 + n(4);
      mem = Math.max(mem, 11_900 + n(300));
      down = 220e3 + n(60e3);
      up = 70e3 + n(15e3);
    }
    if (aiSession) {
      gpu = 94 + n(4);
      power = 53 + n(2);
      aiCpu = 6 + n(3);
      cpu = Math.max(cpu, 14 + n(4));
      mem += 1500;
      ai = r() < 0.7 ? 1 + Math.floor(r() * 4) : 0;
    }
    if (hot) {
      gpu = 99;
      power = 55;
    }
    const target = 40 + gpu * 0.36 + (power > 40 ? 4 : 0) + (hot ? 17 : 0);
    temp += (target - temp) * 0.35 + n(0.4);
    let rtt = 5 + n(1.5) + (gaming ? 2 : 0);
    let loss = r() < 0.004 ? 5 : 0;
    if (incident) {
      rtt = 160 + n(60);
      loss = 25 + n(15);
    }
    out.push({ t, cpu: Math.max(0, Math.min(100, cpu)), aiCpu, mem: Math.min(MEM_TOTAL, mem), gpu: Math.max(0, Math.min(100, gpu)), temp, power, rtt, loss, down: Math.max(0, down), up: Math.max(0, up), ai });
  }
  return out;
}
