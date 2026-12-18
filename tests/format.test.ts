import assert from "node:assert/strict";
import { test } from "node:test";
import { formatCount } from "../src/format.ts";

test("formatCount leaves small numbers as they are", () => {
  assert.equal(formatCount(0), "0");
  assert.equal(formatCount(1), "1");
  assert.equal(formatCount(999), "999");
});

test("formatCount shortens thousands, millions and billions", () => {
  assert.equal(formatCount(1000), "1K");
  assert.equal(formatCount(1200), "1.2K");
  assert.equal(formatCount(343000), "343K");
  assert.equal(formatCount(23600000), "24M");
  assert.equal(formatCount(6152705783), "6.2B");
});

test("formatCount never says 1000K", () => {
  assert.equal(formatCount(999950), "1M");
  assert.equal(formatCount(999499), "999K");
  assert.equal(formatCount(999500), "1M");
  assert.equal(formatCount(999_999_999), "1B");
});

test("formatCount gives one decimal only below ten of a unit", () => {
  assert.equal(formatCount(1049), "1K");
  assert.equal(formatCount(1050), "1.1K");
  assert.equal(formatCount(9900), "9.9K");
  assert.equal(formatCount(9960), "10K");
  assert.equal(formatCount(10_400), "10K");
  assert.equal(formatCount(15_500), "16K");
  assert.equal(formatCount(1_000_000), "1M");
  assert.equal(formatCount(1_500_000), "1.5M");
  assert.equal(formatCount(12_345_678), "12M");
});
