// The open note following another writer's save (`docs/design.md`, 「Editing and saving」): another window, a
// member or an agent's tool saved the note while it stood open. With nothing unsent on the screen, the note
// takes the saved document; with words the reader has not sent yet, the two are laid together block by block,
// each top-level block named by its id, so the reader's unsent words are never lost to the other save.

import { BLOCK_ATTR } from "./blocks";

import type { DocNode } from "./rows";

/** The reader's document laid on another writer's save, from the document both were made from: the saved
 * document, with every top-level block the reader changed, put in or took out since `base` written the reader's
 * way. A block both changed stands as the reader wrote it, and so does one the reader changed and the other
 * writer took out. The title follows the same rule. Answers null where
 * a top-level block of any of the three holds no id, since such a block cannot be told apart from another. */
export function laidTogether(base: DocNode, mine: DocNode, saved: DocNode): DocNode | null {
  const baseBlocks = blocksOf(base);
  const mineBlocks = blocksOf(mine);
  const savedBlocks = blocksOf(saved);

  if (baseBlocks === null || mineBlocks === null || savedBlocks === null) return null;

  const before = new Map(baseBlocks.map((block) => [idOf(block), block]));
  const now = new Map(mineBlocks.map((block) => [idOf(block), block]));
  const laid: DocNode[] = [];

  for (const block of savedBlocks) {
    const id = idOf(block);
    const was = before.get(id);
    const held = now.get(id);

    if (was === undefined) laid.push(held ?? block);
    else if (held === undefined) continue;
    else laid.push(same(held, was) ? block : held);
  }

  // The blocks the reader put in, and those the reader changed that the other writer took out, each after the
  // block it follows on the reader's screen.
  const standing = new Set(laid.map(idOf));

  mineBlocks.forEach((block, at) => {
    const id = idOf(block);
    const was = before.get(id);

    if (standing.has(id) || (was !== undefined && same(block, was))) return;

    const after = mineBlocks
      .slice(0, at)
      .reverse()
      .find((earlier) => standing.has(idOf(earlier)));
    const place = after === undefined ? 0 : laid.findIndex((one) => idOf(one) === idOf(after)) + 1;

    laid.splice(place, 0, block);
    standing.add(id);
  });

  const title = same(titleOf(mine), titleOf(base)) ? titleOf(saved) : titleOf(mine);

  return { ...saved, content: [...(title === undefined ? [] : [title]), ...laid] };
}

function titleOf(doc: DocNode): DocNode | undefined {
  return (doc.content ?? []).find((node) => node.type === "title");
}

/** The top-level blocks, the title set aside; null where one holds no id or two hold the same. */
function blocksOf(doc: DocNode): DocNode[] | null {
  const blocks = (doc.content ?? []).filter((node) => node.type !== "title");
  const ids = blocks.map(idOf);

  return ids.includes("") || new Set(ids).size !== ids.length ? null : blocks;
}

function idOf(node: DocNode): string {
  const id = node.attrs?.[BLOCK_ATTR];

  return typeof id === "string" ? id : "";
}

function same(left: DocNode | undefined, right: DocNode | undefined): boolean {
  return JSON.stringify(left) === JSON.stringify(right);
}
