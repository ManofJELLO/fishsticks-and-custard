// `node --test server/reports/test.mjs`: the service against SQLite in memory,
// which is what D1 is. Nothing goes online.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";
import worker from "./index.js";
import { summary } from "./read.mjs";
import { network, PER_ADDRESS, PER_DAY, PROBLEMS, STEPS, tidy, today } from "./service.js";

function fresh() {
  const db = new DatabaseSync(":memory:");
  db.exec(readFileSync(new URL("schema.sql", import.meta.url), "utf8"));
  const prepare = (sql) => {
    const bound = (args) => ({
      first: async () => db.prepare(sql).get(...args) ?? null,
      run: async () => db.prepare(sql).run(...args),
    });
    return { ...bound([]), bind: (...args) => bound(args) };
  };
  return { db, env: { DB: { prepare, batch: async (all) => { for (const s of all) await s.run(); } } } };
}

// The same file perf.rs's test makes sure it writes.
const example = readFileSync(new URL("example.json", import.meta.url), "utf8");

const post = (env, body, ip = "192.0.2.1") =>
  worker.fetch(new Request("https://x/v1/report", { method: "POST", body, headers: { "CF-Connecting-IP": ip } }), env);
const rows = (db, table) => db.prepare(`SELECT * FROM ${table}`).all();

test("keeps what FSC sends, and only that", async () => {
  const { db, env } = fresh();
  assert.equal((await post(env, example)).status, 204);
  const [row] = rows(db, "reports");
  assert.deepEqual(JSON.parse(row.report), JSON.parse(example));
  assert.equal(row.day, today());
  // The address is nowhere in the database.
  assert.ok(!JSON.stringify(["reports", "counts", "salts"].map((t) => rows(db, t))).includes("192.0.2.1"));
});

test("knows the names FSC has, and no others", () => {
  const { steps, problems } = JSON.parse(example);
  assert.deepEqual(STEPS, steps.map((s) => s.what));
  assert.deepEqual(PROBLEMS, problems.map((p) => p.what));
});

test("refuses what isn't a report", async () => {
  const { db, env } = fresh();
  const but = (change) => JSON.stringify({ ...JSON.parse(example), ...change });
  for (const bad of ["", "no", "[]", "null", "{}", but({ extra: 1 }), but({ system: 5 }), but({ system: "x".repeat(121) }), but({ system: "a\nb" }), but({ format: 2 }), but({ threads: -1 }), but({ steps: [{ what: "start: ready" }] }), but({ problems: [{ what: "secret", times: 1 }] }), but({ steps: [{ ...JSON.parse(example).steps[0], what: "secret" }] }), '{"__proto__":{},"format":1,"version":"1.0.0","system":"x"}']) {
    assert.equal((await post(env, bad)).status, 400, bad);
  }
  assert.equal((await post(env, "x".repeat(9000))).status, 413);
  const endless = new ReadableStream({ pull: (c) => c.enqueue(new Uint8Array(4096)) });
  const long = new Request("https://x/v1/report", { method: "POST", body: endless, duplex: "half" });
  assert.equal((await worker.fetch(long, env)).status, 413);
  assert.equal((await worker.fetch(new Request("https://x/v1/report"), env)).status, 405);
  assert.equal((await worker.fetch(new Request("https://x/"), env)).status, 404);
  // None of them used up a place.
  assert.deepEqual([rows(db, "reports"), rows(db, "counts")], [[], []]);
});

test("a few a day from one address", async () => {
  const { db, env } = fresh();
  for (let i = 0; i < PER_ADDRESS; i++) assert.equal((await post(env, example)).status, 204);
  assert.equal((await post(env, example)).status, 429);
  assert.equal((await post(env, example, "192.0.2.2")).status, 204);
  assert.equal(rows(db, "reports").length, PER_ADDRESS + 1);
});

test("so many a day from everyone", async () => {
  const { db, env } = fresh();
  db.prepare("INSERT INTO counts VALUES (?, '*', ?)").run(today(), PER_DAY - 1);
  assert.equal((await post(env, example, "192.0.2.1")).status, 204);
  assert.equal((await post(env, example, "192.0.2.2")).status, 429);
  assert.equal(rows(db, "reports").length, 1);
});

test("one IPv6 connection is one address", () => {
  assert.equal(network("2001:db8:1:2:3:4:5:6"), network("2001:0db8:0001:0002::9"));
  assert.notEqual(network("2001:db8:1:2::1"), network("2001:db8:1:3::1"));
  assert.equal(network("2001:db8::1"), "2001:db8:0:0");
  assert.equal(network("::1"), "0:0:0:0");
  assert.equal(network("::ffff:192.0.2.1"), "192.0.2.1");
  assert.equal(network("192.0.2.1"), "192.0.2.1");
});

test("deletes yesterday's counts, and reports after a year", async () => {
  const { db, env } = fresh();
  for (const day of ["2026-12-24", "2026-12-25"]) {
    db.prepare("INSERT INTO counts VALUES (?, 'x', 1)").run(day);
    db.prepare("INSERT INTO salts VALUES (?, 's')").run(day);
  }
  for (const day of ["2025-12-24", "2025-12-25", "2026-12-25"]) db.prepare("INSERT INTO reports (day, report) VALUES (?, '{}')").run(day);
  await tidy(env, "2026-12-25");
  const days = (t) => rows(db, t).map((r) => r.day);
  assert.deepEqual([days("counts"), days("salts"), days("reports")], [["2026-12-25"], ["2026-12-25"], ["2025-12-25", "2026-12-25"]]);
});

test("the summary goes by type of PC and version, slowest first", () => {
  const one = JSON.parse(example);
  const old = { format: 1, version: "0.30.0", system: "Arch Linux (x86_64)", processor: "x", hearing_on: "GPU", gpu: "Some GPU" };
  const [linux, windows] = summary([one, one, old]);
  assert.deepEqual([linux.name, linux.steps], ["Linux, Some GPU, FSC 0.30.0", []]);
  assert.equal(windows.name, "Windows, CPU (2 cores), FSC 0.30.0");
  assert.deepEqual(windows.steps[0], { what: "start: ready", middle: 34000, slow: 41000, reports: 2 });
  assert.equal(windows.problems[0].times, 4);
});
