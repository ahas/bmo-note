import { describe, expect, test } from "bun:test";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

import { INSERTS, KINDS, MARKS } from "../app/domain/format";
import { PACKS, keysOf, word } from "./words";

// The bundle as a console finds it: the words every key the screens ask for, in both
// locales, under the bundle's namespace, and every line told on the console's one message pill.

const root = new URL("..", import.meta.url).pathname;

function files(folder: string): string[] {
  return readdirSync(folder).flatMap((name) => {
    const path = join(folder, name);

    return statSync(path).isDirectory() ? files(path) : [path];
  });
}

const sources = [...files(join(root, "app")), ...files(join(root, "shared")), ...files(join(root, "console"))].filter((path) => /\.(ts|vue)$/.test(path));

describe("the words", () => {
  test("every locale holds the same keys, all under the bundle's namespace", () => {
    for (const [locale, pack] of Object.entries(PACKS)) expect(keysOf(pack).sort(), locale).toEqual(keysOf(PACKS.en).sort());
    expect(keysOf(PACKS.ko).every((key) => key.startsWith("note."))).toBe(true);
  });

  test("no word holds a bare @ or |, which the translator reads as a linked message and a plural", () => {
    for (const pack of Object.values(PACKS)) {
      for (const key of keysOf(pack)) {
        const said = word(pack, key)!.replace(/\{'[^']*'\}/gu, "");

        expect(said.includes("@"), key).toBe(false);
        if (!key.endsWith("_count")) expect(said.includes("|"), key).toBe(false);
      }
    }
  });

  test("every key the screens ask for is held", () => {
    // The bar's own names: the marks and kinds reach the packs through template heads, written whole here.
    const asked = new Set(sources.flatMap((path) => [...readFileSync(path, "utf8").matchAll(/["'`](note\.(?:section|sort|search|action|label|mark|kind|talk|empty|status|question|error|comment|link|editor|slash|insert|block|agent|share)\.[a-z_0-9]+)["'`]/g)].map((match) => match[1]!)));

    for (const mark of MARKS) asked.add(`note.mark.${mark.id}`);
    for (const kind of KINDS) asked.add(`note.kind.${kind.id}`);
    for (const insert of INSERTS) asked.add(`note.insert.${insert.id}`);

    expect(asked.size).toBeGreaterThan(20);

    // The lines a refused save names by code are built at the moment of the refusal, not written whole.
    for (const code of ["bad-doc", "too-large"]) asked.add(`note.error.${code}`);

    const missing = [...asked].filter((key) => Object.values(PACKS).some((pack) => word(pack, key) === undefined));

    expect(missing).toEqual([]);
  });
});

describe("the messages", () => {
  test("every line reaches the console's one message pill, never a toaster or the editor's own box", () => {
    // The console stands the library's toaster down, so a line told through it is lost.
    const roads = /@nuxt\/ui\/composables\/useToast|\buseToast\(|\bwindow\.(?:alert|confirm|prompt)\(/;
    const second = sources.filter((path) => roads.test(readFileSync(path, "utf8")));

    expect(second).toEqual([]);
  });
});
