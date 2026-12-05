// Mochi's room, the pure part (src/modules/quarto/logic.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { addDay, ciStates, frames, isNight, plant, readPills, roomWeather, shortCount, spot, streak, weather } from "../src/modules/quarto/logic.ts";

test("Mochi goes to the door when a pill asks, to the desk when one works, else to bed", () => {
  assert.equal(spot(true, true), "door");
  assert.equal(spot(false, true), "desk");
  assert.equal(spot(false, false), "bed");
  assert.deepEqual(readPills([{ id: "a", mood: "working" }, { id: "b", mood: "ask" }]), { busy: true, asker: "b" });
  assert.deepEqual(readPills([{ id: "a", mood: "idle" }]), { busy: false, asker: null });
});

test("the worst news makes the weather", () => {
  assert.equal(weather([], []), "clear");
  assert.equal(weather(["success"], []), "sun");
  assert.equal(weather(["success", "pending"], []), "cloudy");
  assert.equal(weather(["success"], ["BUILDING"]), "cloudy");
  assert.equal(weather(["failure", "pending"], ["READY"]), "rain");
  assert.equal(weather(["success"], ["ERROR"]), "storm");
  assert.equal(isNight(20), true);
  assert.equal(isNight(7), false);
});

test("CI is read from GitHub's recent repos and the forges' default branches", () => {
  const data = {
    integration_github: { repos: [{ build: { state: "running" } }, { build: null }, { build: { state: "success" } }] },
    integration_gitlab: { ci: [{ ci: "failure" }, { ci: "unknown" }] },
  };
  assert.deepEqual(ciStates(data), ["pending", "success", "failure"]);
  assert.equal(roomWeather(data), "rain");
  assert.equal(roomWeather({ integration_vercel: { deployments: [{ state: "CANCELED", createdAt: 9 }, { state: "ERROR", createdAt: 5 }] } }), "storm");
});

test("the plant grows with the days in a row, and today counts only once it is worked", () => {
  const today = new Date(2026, 11, 5, 12);
  assert.equal(streak([], today), 0);
  assert.equal(streak(["2026-12-04", "2026-12-03"], today), 2, "yesterday still counts");
  assert.equal(streak(["2026-12-05", "2026-12-04", "2026-12-02"], today), 2);
  assert.equal(streak(["2026-12-02"], today), 0);
  assert.deepEqual(addDay(["2026-12-04"], today), ["2026-12-04", "2026-12-05"]);
  assert.deepEqual(addDay(["2026-12-05"], today), ["2026-12-05"]);
  assert.equal(addDay(Array.from({ length: 70 }, (_, i) => `2026-0${1 + Math.floor(i / 28)}-${String(1 + (i % 28)).padStart(2, "0")}`), today).length, 60);
  assert.deepEqual([0, 1, 3, 7].map(plant), ["seed", "sprout", "leafy", "bloom"]);
});

test("a frame shows only once its integration has sent something", () => {
  const now = new Date(2026, 11, 5, 12);
  const f = frames({
    integration_github: { totalStars: 1234 },
    integration_stripe: { currency: "brl", payments: [
      { amount: 5000, createdAt: now.getTime(), status: "succeeded" },
      { amount: 999, createdAt: now.getTime(), status: "failed" },
      { amount: 700, createdAt: now.getTime() - 86_400_000, status: "succeeded" },
    ] },
    integration_n8n: {},
  }, now);
  assert.equal(f.length, 5);
  assert.match(f[0]!.value, /50/);
  assert.equal(f[1]!.value, "★ 1.2k");
  assert.equal(f[2], null);
  assert.equal(f[3], null, "an empty payload is no data");
  assert.equal(shortCount(999), "999");
  assert.equal(shortCount(12_400), "12k");
});
