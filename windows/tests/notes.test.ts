import { test } from "node:test";
import assert from "node:assert/strict";
import { elapsed, rowStatus } from "../src/modules/notes/logic.ts";

test("notes: elapsed reads like a clock", () => {
  assert.equal(elapsed(0), "0:00");
  assert.equal(elapsed(65_000), "1:05");
  assert.equal(elapsed(3_725_000), "1:02:05");
  assert.equal(elapsed(-5), "0:00");
});

test("notes: a row says its length and to-dos once ready", () => {
  assert.equal(rowStatus({ status: "ready", start: 0, end: 125_000, todos: 2 }), "2:05 · 2 tarefas");
  assert.equal(rowStatus({ status: "ready", start: 0, end: 60_000, todos: 1 }), "1:00 · 1 tarefa");
  assert.equal(rowStatus({ status: "ready", start: 0, end: null, todos: 0 }), "");
  assert.equal(rowStatus({ status: "failed", start: 0, end: null, todos: 0 }), "falhou");
});
