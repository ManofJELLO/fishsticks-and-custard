// `node server/reports/read.mjs`: what the reports sent so far say, by type of
// PC and version, the slowest steps first. Needs `npx wrangler login`. With a
// file's name (`wrangler d1 execute ... --json`'s output) it reads that.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/// "Windows, CPU (2 cores)", "Linux, AMD Radeon RX 9060 XT".
export function type(r) {
  const os = /^(Windows|macOS)/.exec(r.system)?.[0] ?? "Linux";
  if (!r.hearing_on) return `${os}, speech recognition not loaded`;
  const runs = r.hearing_on === "GPU" ? (r.gpu ?? "GPU") : `CPU (${r.cores ?? r.threads ?? "?"} cores)`;
  return `${os}, ${runs}`;
}

const middle = (all) => all.sort((a, b) => a - b)[Math.floor((all.length - 1) / 2)];

export function summary(reports) {
  const groups = Map.groupBy(reports, (r) => `${type(r)}, FSC ${r.version}`);
  return [...groups].sort(([a], [b]) => a.localeCompare(b)).map(([name, all]) => {
    // Older ones have no steps.
    const steps = Map.groupBy(all.flatMap((r) => r.steps ?? []), (s) => s.what);
    const problems = Map.groupBy(all.flatMap((r) => r.problems ?? []), (p) => p.what);
    return {
      name,
      reports: all.length,
      processors: [...new Set(all.map((r) => r.processor))],
      // The middle report's middle time, and its slowest tenth.
      steps: [...steps]
        .map(([what, s]) => ({ what, middle: middle(s.map((x) => x.middle_ms)), slow: middle(s.map((x) => x.slowest_tenth_ms)), reports: s.length }))
        .sort((a, b) => b.slow - a.slow),
      problems: [...problems].map(([what, p]) => ({ what, times: p.reduce((n, x) => n + x.times, 0), reports: p.length })).sort((a, b) => b.reports - a.reports),
    };
  });
}

const time = (ms) => (ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`).padStart(9);

function print(groups) {
  for (const g of groups) {
    console.log(`\n${g.name}: ${g.reports} report${g.reports === 1 ? "" : "s"}\n  ${g.processors.join("; ")}`);
    if (g.steps.length) console.log("     middle  slow tenth");
    for (const s of g.steps) console.log(`  ${time(s.middle)}   ${time(s.slow)}  ${s.what}`);
    for (const p of g.problems) console.log(`  ! ${p.what}: ${p.times} times, in ${p.reports} of ${g.reports}`);
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const shell = process.platform === "win32"; // npx is a script there, and its shell takes the words apart
  const sql = "SELECT report FROM reports";
  const args = ["-y", "wrangler", "d1", "execute", "fsc-reports", "--remote", "--json", "--command", shell ? `"${sql}"` : sql];
  const here = fileURLToPath(new URL(".", import.meta.url));
  const out = process.argv[2] ? readFileSync(process.argv[2], "utf8") : execFileSync("npx", args, { cwd: here, encoding: "utf8", shell, maxBuffer: 2 ** 30 });
  print(summary(JSON.parse(out)[0].results.map((r) => JSON.parse(r.report))));
}
