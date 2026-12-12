import { readFileSync, writeFileSync } from "node:fs";
import { expect } from "vitest";

/** Fixture `name` from tests/fixtures, with Unix line ends. */
export const fixture = (name: string) => readFileSync(new URL(`./fixtures/${name}`, import.meta.url), "utf8").replace(/\r\n/g, "\n");

/**
 * Compares `text` with fixture `name`, which the Rust tests in src-tauri read. With UPDATE_FIXTURES=1
 * in the environment the fixture is written instead.
 */
export function expectFixture(name: string, text: string): void {
  if (process.env.UPDATE_FIXTURES) writeFileSync(new URL(`./fixtures/${name}`, import.meta.url), text);
  expect(text).toBe(fixture(name));
}
