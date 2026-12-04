import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync } from "node:fs";

import { chromium } from "playwright-core";

import ko from "../../i18n/ko.json";
import { docOf, FIXTURE, seeded } from "./fixture";
import { AGENT_LINE, stoodUp } from "./stack";

import type { Browser, Locator, Page } from "playwright-core";
import type { Stack } from "./stack";

// What a person does with the note editor (docs/design.md, 「The console surface」, 「Note links」, 「Comments」,
// 「Agent」), in Korean, at a desktop's width by a pointer and at a phone's by a finger, read from what the browser
// draws: a title and lines written past the scroll's foot with the caret kept in sight, saved and read back; a line
// turned into a heading from the bar and a word made bold, each key standing pressed; the selection toolbar
// standing whole inside the screen; a note link put in with `[[`, pressed to open the linked note, and the
// backlink listed there; a comment laid on words, its field and its thread standing in the document under its line
// and the lines closing back as it goes, answered, resolved and reopened in place, its tint following, and reached
// again from its words and from the comments list; and the Agent over a line against the stand-in agency, its
// result inserted below the line; a change the hosted tool makes arriving in the open note without a reload, as
// another window's does, the reader's unsent words standing beside it; and a note the hosted tool makes standing
// in the open screen's list without a reload, opened from it, and opened by the link the tool makes. A picture of
// each is kept.
// Skipped where the browser build is not on the machine.

const ready = existsSync(chromium.executablePath());

const STACK_MS = 900_000;
const TEST_MS = 600_000;
const STANDING_MS = 300_000;

const SHOTS = process.env.BMO_NOTE_SHOTS ?? "/tmp/note-renewal-shots";
const LOCALE_COOKIE = "bmo-dev-locale";
const STILL = "*, *::before, *::after { transition: none !important; animation-duration: 0s !important; }";

const WORDS = ko.note;

// The note every link is laid to: the fixture's budget note, found by a run of its title.
const TARGET = FIXTURE.notes[1]!;
const TARGET_TERM = FIXTURE.words.search;

const WIDTHS = [
  { name: "a desktop's width by a pointer", width: 1280, height: 800, touch: false },
  { name: "a phone's width by a finger", width: 360, height: 780, touch: true }
] as const;

type Width = (typeof WIDTHS)[number];

let stack: Stack | null = null;
let browser: Browser;

beforeAll(async () => {
  if (!ready) return;

  mkdirSync(SHOTS, { recursive: true });
  stack = await stoodUp();
  browser = await chromium.launch();

  // The dev host builds the screen's sources and finds the packages they import the first time a note asks for
  // them, reloading the page as it does; two passes over an open note let that settle before the notes are made.
  for (let pass = 0; pass < 2; pass += 1) {
    const page = await opened(WIDTHS[0], "/note");

    await page.locator("[data-navigator-list]").waitFor({ state: "attached", timeout: STANDING_MS });
    if (pass === 1) await seeded(page, [TARGET]);
    await page.context().close();
  }

  const warm = await opened(WIDTHS[0], `/note/${TARGET.id}`);

  await warm.locator("[data-note-editor] .ProseMirror").waitFor({ timeout: STANDING_MS });
  await warm.waitForTimeout(3_000);
  await warm.context().close();
}, STACK_MS);

afterAll(async () => {
  await browser?.close();
  await stack?.down();
}, STACK_MS);

async function opened(width: Width, path: string): Promise<Page> {
  const host = stack!.host;
  const context = await browser.newContext({ viewport: { width: width.width, height: width.height }, hasTouch: width.touch, isMobile: width.touch });

  context.setDefaultTimeout(STANDING_MS);
  await context.addCookies([{ name: LOCALE_COOKIE, value: "ko", url: host }]);

  const page = await context.newPage();

  await page.goto(`${host}${path}`);
  await page.addStyleTag({ content: STILL });

  return page;
}

/** A fresh note of the reader's own holding `lines`, made through the relay, and the page standing on it. */
async function noteOpened(width: Width, id: string, title: string, lines: string[]): Promise<Page> {
  const page = await opened(width, "/note");

  await page.locator("[data-note-bar]").first().waitFor({ timeout: STANDING_MS });
  await page.evaluate(
    async ({ id, doc }) => {
      await fetch("/proxy/note/notes", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ id, doc }) });
    },
    { id, doc: docOf(title, lines) }
  );
  await page.goto(`${stack!.host}/note/${id}`);
  await document(page).waitFor({ timeout: STANDING_MS });
  await page.addStyleTag({ content: STILL });

  return page;
}

function document(page: Page): Locator {
  return page.locator("[data-note-editor] .ProseMirror");
}

/** Presses as the width's hand does: a finger's tap, a pointer's click. */
async function press(width: Width, target: Locator): Promise<void> {
  if (width.touch) await target.tap();
  else await target.click();
}

/** Puts the caret at the end of a line by the width's hand. */
async function caretAtEnd(width: Width, line: Locator): Promise<void> {
  await press(width, line);
  await line.page().keyboard.press("End");
}

/** Chooses a line's words: the caret at its end, then the line taken by the keyboard. */
async function chooseLine(width: Width, line: Locator): Promise<void> {
  await caretAtEnd(width, line);
  await line.page().keyboard.press("Shift+Home");
}

/** Waits until the bar says the note is saved. */
async function saved(page: Page): Promise<void> {
  await page.locator("[data-note-state]").getByText(WORDS.label.saved, { exact: true }).waitFor({ timeout: STANDING_MS });
}

/** Whether a box stands whole inside the window. */
async function insideWindow(page: Page, target: Locator): Promise<boolean> {
  const box = (await target.boundingBox())!;
  const view = page.viewportSize()!;

  return box.x >= -0.5 && box.y >= -0.5 && box.x + box.width <= view.width + 0.5 && box.y + box.height <= view.height + 0.5;
}

async function shot(page: Page, width: Width, state: string): Promise<void> {
  await page.evaluate(() => globalThis.document.fonts.ready);
  await page.waitForTimeout(500);
  await page.screenshot({ path: `${SHOTS}/editor-${width.width}-${state}.png` });
}

describe.skipIf(!ready).each(WIDTHS)("the note editor at $name", (width) => {
  test(
    "a title and lines written past the scroll's foot keep the caret in sight, and the note reads back as written",
    async () => {
      const id = `write-${width.width}`;
      const page = await noteOpened(width, id, "", [""]);
      const title = page.locator("h1[data-note-title]");

      await press(width, title);
      await page.keyboard.type("Weekly plan");
      await page.keyboard.press("Enter");

      const scroll = page.locator("[data-note-editor]");

      for (let line = 1; line <= 40; line += 1) {
        await page.keyboard.type(`Line ${line} of the plan`);

        // Every tenth line, the caret at the end of the words just written stands inside the note's scroll.
        if (line % 10 === 0) {
          // The caret's own box, or, where the browser draws a caret at a text's end with an empty one, the
          // line it stands in.
          const caret = await page.evaluate(() => {
            const selection = globalThis.getSelection();
            const range = selection === null || selection.rangeCount === 0 ? null : selection.getRangeAt(0);
            const own = range?.getClientRects()[0];

            if (own !== undefined && own.height > 0) return { top: own.top, bottom: own.bottom };

            const node = selection?.anchorNode ?? null;
            const line = (node instanceof Element ? node : node?.parentElement)?.closest("p, h1, h2, h3, li");
            const box = line?.getBoundingClientRect();

            return box === undefined ? null : { top: box.top, bottom: box.bottom };
          });
          const view = (await scroll.boundingBox())!;

          expect(caret).not.toBeNull();
          expect(caret!.bottom).toBeLessThanOrEqual(view.y + view.height + 0.5);
          expect(caret!.top).toBeGreaterThanOrEqual(view.y - 0.5);
        }

        await page.keyboard.press("Enter");
      }

      await saved(page);
      await shot(page, width, "written");
      await page.reload();
      await document(page).waitFor({ timeout: STANDING_MS });
      expect(await title.textContent()).toBe("Weekly plan");
      expect(await document(page).getByText("Line 40 of the plan", { exact: true }).count()).toBe(1);
      await page.context().close();
    },
    TEST_MS
  );

  test(
    "the bar turns a line into a heading and makes a word bold, each key standing pressed, and the selection toolbar stands inside the screen",
    async () => {
      const page = await noteOpened(width, `format-${width.width}`, "Format", ["Heading words", "bold words here"]);
      const lines = document(page).locator("p");
      const bar = page.getByRole("toolbar", { name: WORDS.label.toolbar });

      await caretAtEnd(width, lines.first());
      await press(width, bar.locator("[data-bar=kind]"));
      await press(width, page.getByRole("option", { name: WORDS.kind.h2, exact: true }));
      await document(page).locator("h2", { hasText: "Heading words" }).waitFor({ timeout: STANDING_MS });

      const boldLine = document(page).locator("p", { hasText: "bold words here" });

      await chooseLine(width, boldLine);

      const selectionBar = page.locator("[data-selection-bar]");

      await selectionBar.waitFor({ timeout: STANDING_MS });
      expect(await insideWindow(page, selectionBar)).toBe(true);
      await shot(page, width, "selection-bar");

      await press(width, bar.locator("[data-bar=bold]"));
      await document(page).locator("strong", { hasText: "bold words here" }).waitFor({ timeout: STANDING_MS });
      expect(await bar.locator("[data-bar=bold]").getAttribute("aria-pressed")).toBe("true");
      await saved(page);
      await page.context().close();
    },
    TEST_MS
  );

  test(
    "a note link put in with [[ opens the linked note, which lists the note linking to it",
    async () => {
      const source = `links-${width.width}`;
      const page = await noteOpened(width, source, `Links ${width.width}`, ["See "]);

      await caretAtEnd(width, document(page).locator("p").first());
      await page.keyboard.type(`[[${TARGET_TERM}`);

      const option = page.getByRole("option", { name: new RegExp(TARGET.title) });

      await option.waitFor({ timeout: STANDING_MS });
      expect(await insideWindow(page, page.getByRole("listbox"))).toBe(true);
      await shot(page, width, "link-menu");
      await page.keyboard.press("Enter");

      const link = document(page).locator("a[data-note-link]");

      await link.waitFor({ timeout: STANDING_MS });
      expect(await link.textContent()).toContain(TARGET.title);
      await saved(page);

      await press(width, link);
      await page.waitForURL(new RegExp(`/note/${TARGET.id}$`), { timeout: STANDING_MS });

      const backlink = page.locator("[data-backlink]", { hasText: `Links ${width.width}` });

      await backlink.waitFor({ timeout: STANDING_MS });
      await shot(page, width, "backlinks");
      await press(width, backlink);
      await page.waitForURL(new RegExp(`/note/${source}$`), { timeout: STANDING_MS });
      await page.context().close();
    },
    TEST_MS
  );

  test(
    "a comment laid on words opens under its line, is answered, resolved and reopened in place, and closes back",
    async () => {
      const page = await noteOpened(width, `comments-${width.width}`, "Comments", ["The words to talk about", "Another line"]);
      const line = document(page).locator("p", { hasText: "The words to talk about" });
      const next = document(page).locator("p", { hasText: "Another line" });

      await chooseLine(width, line);
      await press(width, page.locator("[data-selection=comment]"));

      // The lines part under the commented line and the form stands between them, inside the document.
      const gap = document(page).locator("[data-comment-gap]");
      const thread = gap.locator("[data-comment-thread]");
      const field = thread.locator("textarea");

      await field.waitFor({ timeout: STANDING_MS });

      const below = async (): Promise<void> => {
        const [lineBox, gapBox, nextBox] = await Promise.all([line.boundingBox(), gap.boundingBox(), next.boundingBox()]);

        expect(gapBox!.y).toBeGreaterThanOrEqual(lineBox!.y + lineBox!.height - 0.5);
        expect(nextBox!.y).toBeGreaterThanOrEqual(gapBox!.y + gapBox!.height - 0.5);
        expect(gapBox!.x + gapBox!.width).toBeLessThanOrEqual(page.viewportSize()!.width + 0.5);
      };

      await below();
      await shot(page, width, "comment-field");
      await field.fill("Is this the right word?");
      // On a phone Enter breaks the line, so the comment goes by its key at every width.
      await press(width, thread.locator("[data-comment-send]"));
      await thread.locator("[data-comment]").first().waitFor({ timeout: STANDING_MS });
      await document(page).locator(".note-comment-open").first().waitFor({ timeout: STANDING_MS });
      expect(await page.locator("[data-comments-key]").textContent()).toContain("1");

      await thread.locator("textarea").fill("It is.");
      await press(width, thread.locator("[data-comment-send]"));
      await thread.locator("[data-comment]").nth(1).waitFor({ timeout: STANDING_MS });
      await below();
      await shot(page, width, "comment-thread");

      await press(width, thread.locator("[data-thread-resolve]"));
      await thread.locator("[data-thread-reopen]").waitFor({ timeout: STANDING_MS });
      expect(await document(page).locator(".note-comment-open").count()).toBe(0);
      await press(width, thread.locator("[data-thread-reopen]"));
      await document(page).locator(".note-comment-open").first().waitFor({ timeout: STANDING_MS });

      // The close key puts the gap away and the lines close back; the marked words pressed open it again.
      await press(width, thread.locator("[data-comment-close]"));
      await gap.waitFor({ state: "detached", timeout: STANDING_MS });
      await press(width, document(page).locator(".note-comment-open").first());
      await thread.locator("[data-comment]").nth(1).waitFor({ timeout: STANDING_MS });
      await press(width, thread.locator("[data-comment-close]"));
      await gap.waitFor({ state: "detached", timeout: STANDING_MS });

      // The comments key lists the thread, and choosing it opens it under its words.
      await press(width, page.locator("[data-comments-key]"));
      await press(width, page.locator("[data-comment-row]").first());
      await thread.waitFor({ timeout: STANDING_MS });
      await below();
      await saved(page);

      // The mark stands in the stored document, so the thread reads as anchored.
      await page.reload();
      await document(page).locator(".note-comment-open").first().waitFor({ timeout: STANDING_MS });
      await page.context().close();
    },
    TEST_MS
  );

  test(
    "a talk's second round goes on in the session its first answered on, handed the instruction alone",
    async () => {
      const page = await noteOpened(width, `talk-${width.width}`, "Talk", ["A line to talk about"]);
      const said = page.getByPlaceholder(WORDS.talk.placeholder);

      await press(width, page.getByRole("button", { name: WORDS.action.talk, exact: true }));
      await said.waitFor({ timeout: STANDING_MS });

      for (const [round, words] of ["Add a line", "Add one more"].entries()) {
        const before = stack!.asked.length;

        await said.fill(words);
        await press(width, page.getByRole("button", { name: WORDS.action.send, exact: true }));
        await document(page).locator("p", { hasText: AGENT_LINE }).nth(round).waitFor({ timeout: STANDING_MS });
        expect(stack!.asked.length).toBe(before + 1);
      }

      const [first, second] = stack!.asked.slice(-2);

      expect([first!.continues, first!.lines, first!.instruction]).toEqual([null, "A line to talk about", "Add a line"]);
      expect(second!.continues).not.toBeNull();
      expect(second!.handed).toEqual(["instruction"]);
      expect(second!.instruction).toBe("Add one more");
      await shot(page, width, "talk-second-round");
      await saved(page);
      await page.context().close();
    },
    TEST_MS
  );

  test(
    "the Agent over a line shows the stand-in agent's answer under it and inserts it below",
    async () => {
      const page = await noteOpened(width, `agent-${width.width}`, "Agent", ["A line for the agent", "The line after"]);
      const line = document(page).locator("p", { hasText: "A line for the agent" });

      await chooseLine(width, line);
      await press(width, page.locator("[data-selection=agent]"));

      const field = page.getByPlaceholder(WORDS.agent.placeholder);

      await field.waitFor({ timeout: STANDING_MS });
      await field.fill("Say it again");
      await page.keyboard.press("Enter");
      await page.getByText(AGENT_LINE, { exact: true }).first().waitFor({ timeout: STANDING_MS });
      await shot(page, width, "agent-result");

      const asked = stack!.asked.at(-1)!;

      expect([asked.lines, asked.instruction]).toEqual(["A line for the agent", "Say it again"]);
      expect(asked.instructions).toContain("The lines are one passage of the note.");

      await press(width, page.getByRole("button", { name: WORDS.agent.below, exact: true }));

      const texts = await document(page).locator("p").allTextContents();

      expect(texts.indexOf(AGENT_LINE)).toBe(texts.indexOf("A line for the agent") + 1);
      await saved(page);
      await page.context().close();
    },
    TEST_MS
  );

  test(
    "a change the hosted tool makes arrives in the open note without a reload, and words the reader has not sent yet stand beside it",
    async () => {
      const id = `follow-${width.width}`;
      const page = await noteOpened(width, id, "Follow", ["The reader's first line", "The reader's second line"]);
      const lines = document(page).locator("p");

      // The reader's supervisor puts a line at the note's end with the hosted tool, against the version the tool
      // read: the same change of part of a note another window or a member makes.
      const change = async (words: string): Promise<string> => {
        const note = `1:${id}`;
        const read = await stack!.tool("note_read", { note });
        const changed = await stack!.tool("note_change", {
          note,
          version: read.structured.version,
          changes: [{ op: "insert", nodes: [{ type: "paragraph", content: [{ type: "text", text: words }] }] }]
        });

        return changed.isError ? changed.text : "changed";
      };

      await saved(page);
      expect(await change("A line another writer put in")).toBe("changed");
      await document(page).getByText("A line another writer put in", { exact: true }).waitFor({ timeout: STANDING_MS });
      await saved(page);
      expect(await page.getByRole("alert").count()).toBe(0);
      await shot(page, width, "followed");

      // The reader writes and, before the words are sent, another line lands from the other writer: both stand.
      await caretAtEnd(width, lines.first());
      await page.keyboard.type(", written now");
      expect(await change("A second line from the other writer")).toBe("changed");
      await document(page).getByText("A second line from the other writer", { exact: true }).waitFor({ timeout: STANDING_MS });
      await saved(page);
      expect(await lines.allTextContents()).toEqual([
        "The reader's first line, written now",
        "The reader's second line",
        "A line another writer put in",
        "A second line from the other writer"
      ]);
      expect(await page.getByRole("alert").count()).toBe(0);
      await shot(page, width, "laid-together");

      // What the screen shows is what the service holds.
      await page.reload();
      await document(page).waitFor({ timeout: STANDING_MS });
      expect(await lines.allTextContents()).toEqual([
        "The reader's first line, written now",
        "The reader's second line",
        "A line another writer put in",
        "A second line from the other writer"
      ]);
      await page.context().close();
    },
    TEST_MS
  );

  test(
    "a note the hosted tool makes stands in the open screen's list without a reload, opens from it, takes the tool's change of one line in place, and opens by the link the tool makes",
    async () => {
      const title = `Made by the tool at ${width.width}`;
      const page = await opened(width, "/note");

      // The list stands open, in its drawer on a phone, before the tool makes the note.
      await page.locator("[data-navigator-key], [data-navigator-list]").first().waitFor({ state: "attached", timeout: STANDING_MS });
      if (width.touch) await press(width, page.locator("[data-navigator-key]").first());

      const navigator = page.locator("[data-navigator]:visible");

      await navigator.locator("[data-navigator-list] [data-mine]").waitFor({ timeout: STANDING_MS });

      const made = await stack!.tool("note_make", { title, lines: ["A line the tool wrote"] });

      expect(made.isError).toBe(false);

      const id = String(made.structured.id);
      // The list follows the save the tool made, as it follows another window's.
      const row = navigator.locator(`[data-mine] [data-note$="/${id}"]`).first();

      await row.waitFor({ timeout: STANDING_MS });
      expect(await insideWindow(page, row)).toBe(true);
      await shot(page, width, "tool-made");
      await press(width, row.locator("a").first());
      await page.waitForURL(new RegExp(`/note/${id}$`), { timeout: STANDING_MS });
      await document(page).getByText("A line the tool wrote", { exact: true }).waitFor({ timeout: STANDING_MS });
      await saved(page);

      // The tool rewrites that line by its block id from the note's first version, and the open note takes it.
      const note = String(made.structured.ref);
      const read = await stack!.tool("note_read", { note });
      const line = (read.structured.blocks as { block: string }[])[0]!.block;
      const changed = await stack!.tool("note_change", {
        note,
        version: 1,
        changes: [{ op: "replace", block: line, node: { type: "paragraph", content: [{ type: "text", text: "A line the tool changed" }] } }]
      });

      expect(changed.isError).toBe(false);
      await document(page).getByText("A line the tool changed", { exact: true }).waitFor({ timeout: STANDING_MS });
      await saved(page);
      expect(await page.getByRole("alert").count()).toBe(0);
      await shot(page, width, "tool-changed");

      // The page the tool's link answers opens the note to whoever holds the console's address.
      const link = await stack!.tool("note_link", { note });

      expect(link.isError).toBe(false);

      const holder = await opened(width, String(link.structured.page));

      await holder.locator("[data-note-editor]").getByText("A line the tool changed", { exact: true }).waitFor({ timeout: STANDING_MS });
      await shot(holder, width, "tool-link");
      await holder.context().close();
      await page.context().close();
    },
    TEST_MS
  );
});
