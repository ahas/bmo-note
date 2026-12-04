import { describe, expect, test } from "bun:test";

import { laidTogether } from "../app/domain/follow";

import type { DocNode } from "../app/domain/rows";

// The reader's unsent words laid on another writer's save, block by block (`docs/design.md`, 「Editing and
// saving」).

const line = (block: string, words: string): DocNode => ({ type: "paragraph", attrs: { block }, content: [{ type: "text", text: words }] });
const title = (words: string): DocNode => ({ type: "title", content: [{ type: "text", text: words }] });
const doc = (...content: DocNode[]): DocNode => ({ type: "doc", content });

describe("laidTogether", () => {
  const base = doc(title("Plans"), line("a", "one"), line("b", "two"), line("c", "three"));

  test("keeps what the reader changed and what the other writer changed, each in its own blocks", () => {
    const mine = doc(title("Plans"), line("a", "one, mine"), line("b", "two"), line("n", "new of mine"), line("c", "three"));
    const saved = doc(title("Plans for May"), line("a", "one"), line("b", "two, theirs"), line("t", "new of theirs"));

    expect(laidTogether(base, mine, saved)).toEqual(
      doc(title("Plans for May"), line("a", "one, mine"), line("b", "two, theirs"), line("n", "new of mine"), line("t", "new of theirs"))
    );
  });

  test("a block both changed stands as the reader wrote it, and so does a title", () => {
    const mine = doc(title("Mine"), line("a", "mine"), line("b", "two"), line("c", "three"));
    const saved = doc(title("Theirs"), line("a", "theirs"), line("b", "two"), line("c", "three"));

    expect(laidTogether(base, mine, saved)).toEqual(doc(title("Mine"), line("a", "mine"), line("b", "two"), line("c", "three")));
  });

  test("a block the reader changed stands where the other writer took it out", () => {
    const mine = doc(title("Plans"), line("a", "one"), line("b", "two, mine"), line("c", "three"));
    const saved = doc(title("Plans"), line("a", "one"), line("c", "three"));

    expect(laidTogether(base, mine, saved)).toEqual(doc(title("Plans"), line("a", "one"), line("b", "two, mine"), line("c", "three")));
  });

  test("a block the reader took out stays out, and a block put in first stands first", () => {
    const mine = doc(title("Plans"), line("f", "first of mine"), line("a", "one"), line("c", "three"));
    const saved = doc(title("Plans"), line("a", "one"), line("b", "two, theirs"), line("c", "three"));

    expect(laidTogether(base, mine, saved)).toEqual(doc(title("Plans"), line("f", "first of mine"), line("a", "one"), line("c", "three")));
  });

  test("answers null where a top-level block holds no id or two hold one", () => {
    const loose: DocNode = { type: "paragraph", content: [{ type: "text", text: "no id" }] };

    expect(laidTogether(base, doc(title("Plans"), loose), base)).toBeNull();
    expect(laidTogether(base, base, doc(title("Plans"), line("a", "x"), line("a", "y")))).toBeNull();
  });
});
