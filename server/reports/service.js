// Takes the performance reports people choose to send from FSC's tray menu
// (crates/fsc-core/src/perf.rs) and keeps them in a private database. It only
// takes them: nothing here gives one back.
//
// FSC's code is public, so anything can post here. What counts is checked
// here: the size, every field, and how many come in a day.

export const PER_ADDRESS = 3;
export const PER_DAY = 500;
const MAX_BYTES = 8 * 1024;
const KEEP_MONTHS = 12;

const text = (max) => (v) => typeof v === "string" && v.length <= max && !/[\u0000-\u001f\u007f]/.test(v);
const number = (max) => (v) => typeof v === "number" && v >= 0 && v <= max;
const whole = (max) => (v) => Number.isInteger(v) && v >= 0 && v <= max;
const howMany = whole(0xffffffff);
const object = (fields, needed = []) => (v) =>
  v !== null && typeof v === "object" && !Array.isArray(v) &&
  needed.every((k) => Object.hasOwn(v, k)) &&
  Object.entries(v).every(([k, x]) => Object.hasOwn(fields, k) && fields[k](x));
const list = (max, item) => (v) => Array.isArray(v) && v.length <= max && v.every(item);

// The steps and problems there are (`Step` and `Problem` in timings.rs): no
// other words are taken.
export const STEPS = [
  "start: the app itself",
  "start: checking the models' files",
  "start: ONNX Runtime",
  "start: speech detector",
  "start: end-of-turn model",
  "start: model that knows your voice",
  "start: finding the GPU",
  "start: wake phrase model",
  "start: wake phrase model's speed test",
  "start: main speech model",
  "start: main speech model's speed test",
  "start: reply voice",
  "start: ready",
  "start: ready, first time on a version",
  "start: listening for the wake phrase",
  "live text model loading",
  "microphone opening",
  "microphone's first sound",
  "wake phrase: one check",
  "wake phrase: noticing it",
  "popup on screen (wake phrase)",
  "popup on screen (key)",
  "popup on screen (tray or command)",
  "hearing: pause before you're taken as finished",
  "hearing: up to 3 s of speech",
  "hearing: 3 to 10 s of speech",
  "hearing: over 10 s of speech",
  "hearing: wait after the pause",
  "answer: in all",
  "answer: the AI",
  "answer: its tools",
  "answer: your permission",
  "answer: FSC",
  "speaking: first sound",
  "speaking: speaker's own delay",
  "speaking: gap, the voice not being ready",
];
export const PROBLEMS = [
  "microphone missing",
  "microphone didn't open",
  "microphone stopped",
  "microphone silent",
  "speaker failed",
  "speech detector didn't load",
  "end-of-turn model didn't load",
  "wake phrase model didn't load",
  "speech model didn't load",
  "speech recognition failed",
  "live text failed",
  "reply voice didn't load",
  "speaking failed",
  "wake phrase: false alarm",
  "AI didn't start",
];
const one = (of) => (v) => of.includes(v);

// `Report` in perf.rs. A field that isn't here is refused, not dropped.
const report = object(
  {
    format: (v) => v === 1,
    version: (v) => typeof v === "string" && /^\d+\.\d+\.\d+$/.test(v) && v.length <= 20,
    system: text(120),
    processor: text(120),
    cores: whole(4096),
    threads: whole(4096),
    memory_gb: whole(65536),
    fsc_memory_mb: whole(1e7),
    hearing_on: text(20),
    gpu: text(120),
    gpu_problem: text(40),
    cpu_code: text(120),
    hearing_model: text(80),
    wake_model: text(80),
    voice_quality: text(20),
    voice_speed: number(100000),
    microphone: text(20),
    speaker: text(20),
    steps: list(STEPS.length, object({ what: one(STEPS), times: howMany, middle_ms: howMany, slowest_tenth_ms: howMany, longest_ms: howMany }, ["what", "times", "middle_ms", "slowest_tenth_ms", "longest_ms"])),
    problems: list(PROBLEMS.length, object({ what: one(PROBLEMS), times: howMany }, ["what", "times"])),
  },
  ["format", "version", "system"],
);

export default {
  async fetch(request, env) {
    if (new URL(request.url).pathname !== "/v1/report") return new Response("Not found\n", { status: 404 });
    if (request.method !== "POST") return new Response("POST only\n", { status: 405, headers: { Allow: "POST" } });
    const body = await read(request);
    if (body === null) return new Response("Too big\n", { status: 413 });
    let sent;
    try {
      sent = JSON.parse(body);
    } catch {
      return new Response("Not a report\n", { status: 400 });
    }
    if (!report(sent)) return new Response("Not a report\n", { status: 400 });

    const day = today();
    const who = await scramble(env, day, network(request.headers.get("CF-Connecting-IP") ?? ""));
    if (!(await count(env, day, who, PER_ADDRESS)) || !(await count(env, day, "*", PER_DAY))) {
      return new Response("That's enough for today\n", { status: 429 });
    }
    await env.DB.prepare("INSERT INTO reports (day, report) VALUES (?, ?)").bind(day, JSON.stringify(sent)).run();
    return new Response(null, { status: 204 });
  },

  async scheduled(_event, env) {
    await tidy(env, today());
  },
};

export function today(now = new Date()) {
  return now.toISOString().slice(0, 10);
}

// The body, or null if it's longer than a report can be. Not read past that.
async function read(request) {
  if (Number(request.headers.get("Content-Length") ?? 0) > MAX_BYTES) return null;
  if (!request.body) return "";
  const chunks = [];
  let size = 0;
  for await (const chunk of request.body) {
    size += chunk.byteLength;
    if (size > MAX_BYTES) return null;
    chunks.push(chunk);
  }
  const all = new Uint8Array(size);
  let at = 0;
  for (const c of chunks) {
    all.set(c, at);
    at += c.byteLength;
  }
  return new TextDecoder().decode(all);
}

// One more from `who` today, unless they've had `max`. One statement, so two
// at once can't both take the last place; a refused one writes nothing.
async function count(env, day, who, max) {
  const row = await env.DB.prepare(
    "INSERT INTO counts (day, who, n) VALUES (?1, ?2, 1) ON CONFLICT (day, who) DO UPDATE SET n = n + 1 WHERE n < ?3 RETURNING n",
  ).bind(day, who, max).first();
  return row !== null;
}

// An address with a random salt of the day's, so what's kept isn't the
// address, and is no use once the salt is deleted.
async function scramble(env, day, address) {
  const find = () => env.DB.prepare("SELECT salt FROM salts WHERE day = ?").bind(day).first();
  let row = await find();
  if (!row) {
    // The day's first: yesterday's go now, should the timer not have run.
    await tidy(env, day);
    await env.DB.prepare("INSERT INTO salts (day, salt) VALUES (?, ?) ON CONFLICT (day) DO NOTHING").bind(day, crypto.randomUUID()).run();
    row = await find();
  }
  const key = await crypto.subtle.importKey("raw", new TextEncoder().encode(row.salt), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const mac = await crypto.subtle.sign("HMAC", key, new TextEncoder().encode(address));
  return Array.from(new Uint8Array(mac).slice(0, 16), (b) => b.toString(16).padStart(2, "0")).join("");
}

// An IPv6 connection has a whole /64 of addresses to itself: that counts as one.
export function network(address) {
  if (!address.includes(":")) return address;
  if (address.includes(".")) return address.slice(address.lastIndexOf(":") + 1); // ::ffff:1.2.3.4
  const [head, tail] = address.toLowerCase().split("::");
  const parts = head ? head.split(":") : [];
  if (tail !== undefined) {
    const after = tail ? tail.split(":") : [];
    while (parts.length + after.length < 8) parts.push("0");
    parts.push(...after);
  }
  return parts.slice(0, 4).map((p) => p.replace(/^0+(?=.)/, "")).join(":");
}

// Delete other days' counts and salts, and reports older than `KEEP_MONTHS`.
export async function tidy(env, day) {
  const oldest = new Date(`${day}T00:00:00Z`);
  oldest.setUTCMonth(oldest.getUTCMonth() - KEEP_MONTHS);
  await env.DB.batch([
    env.DB.prepare("DELETE FROM counts WHERE day < ?").bind(day),
    env.DB.prepare("DELETE FROM salts WHERE day < ?").bind(day),
    env.DB.prepare("DELETE FROM reports WHERE day < ?").bind(today(oldest)),
  ]);
}
