import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync } from "node:fs";

import { chromium } from "playwright-core";

import en from "../../i18n/en.json";
import { stoodUp } from "./stack";

import type { Browser, Locator, Page } from "playwright-core";
import type { DocNode } from "../../shared/types";
import type { Stack } from "./stack";

// The flows whose break does harm, driven in a real browser over a throwaway note service and the dev host
// relaying to it: writing and saving, comments, another writer's save beside unsent words, folders and the
// trash, and sharing. Skipped where the browser build is not on the machine.

const ready = existsSync(chromium.executablePath());

// How long the stack is given to build and stand, a test to run, and a screen to stand; the first page the
// dev host serves builds the editor's sources.
const STACK_MS = 900_000;
const TEST_MS = 600_000;
const STANDING_MS = 300_000;

// The dev host's reader cookie, and the made-up accounts its people directory holds.
const READER_COOKIE = "bmo-dev-reader";
const OWNER = "1";
const MEMBER = "2";
const STRANGER = "3";

// The dev host speaks the bundle's words alone; the share dialog's own stand as their keys there.
const CREATE_LINK = "common.action.create_link";
const UNSHARE = "common.action.unshare";

const WORDS = en.note;

let stack: Stack | null = null;
let browser: Browser;

beforeAll(async () => {
  if (!ready) return;

  stack = await stoodUp();
  browser = await chromium.launch();

  // The dev host builds the screen's sources the first time a screen asks for them, reloading the page as it does;
  // two passes over the screen and an open note let that settle.
  for (let pass = 0; pass < 2; pass += 1) {
    const page = await opened("/note");

    await page.locator("[data-navigator-list]").waitFor({ state: "attached", timeout: STANDING_MS });
    if (pass === 1) await made(page, "warm", "Warm", ["One line"]);
    await page.context().close();
  }

  const warm = await opened("/note/warm");

  await editorOf(warm).waitFor({ timeout: STANDING_MS });
  await warm.waitForTimeout(3_000);
  await warm.context().close();
}, STACK_MS);

afterAll(async () => {
  await browser?.close();
  await stack?.down();
}, STACK_MS);

/** A page of the dev host at `path`, presenting `reader` to the service, standing once its bar does; the share
 * page has a bar of its own. */
async function opened(path: string, reader = OWNER): Promise<Page> {
  const host = stack!.host;
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });

  context.setDefaultTimeout(STANDING_MS);
  await context.addCookies([{ name: READER_COOKIE, value: reader, url: host }]);

  const page = await context.newPage();

  await page.goto(`${host}${path}`);
  if (!path.startsWith("/note/share/")) await page.locator("[data-note-bar]").first().waitFor({ timeout: STANDING_MS });

  return page;
}

/** A note's document as the editor writes one: its title node and one paragraph a line. */
function docOf(title: string, lines: string[]): DocNode {
  const text = (words: string): DocNode[] | undefined => (words === "" ? undefined : [{ type: "text", text: words }]);

  return { type: "doc", content: [{ type: "title", content: text(title) }, ...lines.map((line) => ({ type: "paragraph", content: text(line) }))] };
}

/** A note of the reader's own made through the relay. */
async function made(page: Page, id: string, title: string, lines: string[]): Promise<void> {
  await page.evaluate(
    async ({ id, doc }) => {
      const answer = await fetch("/proxy/note/notes", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ id, doc }) });

      if (!answer.ok) throw new Error(`the note was not made: ${answer.status}`);
    },
    { id, doc: docOf(title, lines) }
  );
}

/** A fresh note of the reader's own holding `lines`, and the page standing on it. */
async function noteOpened(id: string, title: string, lines: string[]): Promise<Page> {
  const page = await opened("/note");

  await made(page, id, title, lines);
  await page.goto(`${stack!.host}/note/${id}`);
  await editorOf(page).waitFor({ timeout: STANDING_MS });

  return page;
}

function editorOf(page: Page): Locator {
  return page.locator("[data-note-editor] .ProseMirror");
}

/** What the service answers the reader for a path of its own: the status and the body. */
async function read<T>(page: Page, path: string): Promise<{ status: number; body: T }> {
  return page.evaluate(async (path) => {
    const answer = await fetch(`/proxy/note${path}`);

    return { status: answer.status, body: await answer.json() };
  }, path) as Promise<{ status: number; body: T }>;
}

/** Waits until the document the service holds for a note carries `words`. */
async function stored(page: Page, id: string, words: string): Promise<void> {
  await page.waitForFunction(async ({ id, words }) => JSON.stringify(((await (await fetch(`/proxy/note/notes/${id}`)).json()) as { doc: unknown }).doc).includes(words), { id, words }, { polling: 250, timeout: STANDING_MS });
}

/** Waits until the bar says the note is saved. */
async function saved(page: Page): Promise<void> {
  await page.locator("[data-note-state]").getByText(WORDS.label.saved, { exact: true }).waitFor({ timeout: STANDING_MS });
}

/** Opens a row's menu from its `…` key and chooses an item. */
async function fromMenu(row: Locator, name: string): Promise<void> {
  await row.hover();
  await row.getByRole("button", { name: WORDS.action.more }).last().click();
  // An item's name is its words and the key named beside it.
  await row.page().getByRole("menuitem", { name: new RegExp(`^${name}( |$)`) }).last().click();
}

/** Names the folder whose row stands open for its name. */
async function named(page: Page, name: string): Promise<void> {
  const field = page.locator("[data-folder-name] input, input[data-folder-name]").first();

  await field.fill(name);
  await field.press("Enter");
}

/** The reader's folders, by name. */
async function foldersByName(page: Page): Promise<Record<string, { id: string; parent: string | null }>> {
  const { body } = await read<{ items: { id: string; name: string; parent: string | null }[] }>(page, "/folders");

  return Object.fromEntries(body.items.map((folder) => [folder.name, { id: folder.id, parent: folder.parent }]));
}

describe.skipIf(!ready)("the note screen", () => {
  test(
    "a title and lines written in the editor are saved and read back after a reload",
    async () => {
      const page = await noteOpened("written", "", [""]);
      const title = page.locator("h1[data-note-title]");
      const lines = ["First line of the plan", "Second line of the plan", "Third line of the plan"];

      await title.click();
      await page.keyboard.type("Weekly plan");

      for (const line of lines) {
        await page.keyboard.press("Enter");
        await page.keyboard.type(line);
      }

      await stored(page, "written", lines[2]!);
      await saved(page);
      await page.reload();
      await editorOf(page).waitFor({ timeout: STANDING_MS });
      expect(await title.textContent()).toBe("Weekly plan");
      expect(await editorOf(page).locator("p").allTextContents()).toEqual(lines);
      await page.context().close();
    },
    TEST_MS
  );

  test(
    "a comment laid on words is answered, resolved and reopened, and still marks them after a reload",
    async () => {
      const page = await noteOpened("commented", "Comments", ["The words to talk about", "Another line"]);
      const line = editorOf(page).locator("p", { hasText: "The words to talk about" });

      await line.click();
      await page.keyboard.press("End");
      await page.keyboard.press("Shift+Home");
      await page.locator("[data-selection=comment]").click();

      const thread = editorOf(page).locator("[data-comment-gap] [data-comment-thread]");
      const marked = editorOf(page).locator(".note-comment-open");

      await thread.locator("textarea").fill("Is this the right word?");
      await thread.locator("[data-comment-send]").click();
      await thread.locator("[data-comment]").first().waitFor({ timeout: STANDING_MS });
      await marked.first().waitFor({ timeout: STANDING_MS });

      await thread.locator("textarea").fill("It is.");
      await thread.locator("[data-comment-send]").click();
      await thread.locator("[data-comment]").nth(1).waitFor({ timeout: STANDING_MS });

      await thread.locator("[data-thread-resolve]").click();
      await thread.locator("[data-thread-reopen]").waitFor({ timeout: STANDING_MS });
      expect(await marked.count()).toBe(0);
      await thread.locator("[data-thread-reopen]").click();
      await marked.first().waitFor({ timeout: STANDING_MS });

      // The mark stands in the stored document, so the thread reads as anchored.
      await stored(page, "commented", '"comment"');
      await saved(page);
      await page.reload();
      await marked.first().waitFor({ timeout: STANDING_MS });
      await page.context().close();
    },
    TEST_MS
  );

  test(
    "a change the hosted tool makes arrives in the open note without a reload, and words the reader has not sent yet stand beside it",
    async () => {
      const page = await noteOpened("followed", "Follow", ["The reader's first line", "The reader's second line"]);
      const lines = editorOf(page).locator("p");
      // A loading skeleton takes the alert role too, and is busy; what a failed save or follow raises is not.
      const alerts = page.locator("[role=alert]:not([aria-busy])");

      // The reader's supervisor puts a line at the note's end with the hosted tool, against the version the tool
      // read: the same change of part of a note another window or a member makes.
      const change = async (words: string): Promise<string> => {
        const note = "1:followed";
        const found = await stack!.tool("note_read", { note });
        const changed = await stack!.tool("note_change", {
          note,
          version: found.structured.version,
          changes: [{ op: "insert", nodes: [{ type: "paragraph", content: [{ type: "text", text: words }] }] }]
        });

        return changed.isError ? changed.text : "changed";
      };

      await saved(page);
      expect(await change("A line another writer put in")).toBe("changed");
      await editorOf(page).getByText("A line another writer put in", { exact: true }).waitFor({ timeout: STANDING_MS });
      await saved(page);
      expect(await alerts.allTextContents()).toEqual([]);

      // The reader writes and, before the words are sent, another line lands from the other writer: both stand.
      await lines.first().click();
      await page.keyboard.press("End");
      await page.keyboard.type(", written now");
      expect(await change("A second line from the other writer")).toBe("changed");
      await editorOf(page).getByText("A second line from the other writer", { exact: true }).waitFor({ timeout: STANDING_MS });
      await saved(page);

      const laid = ["The reader's first line, written now", "The reader's second line", "A line another writer put in", "A second line from the other writer"];

      expect(await lines.allTextContents()).toEqual(laid);
      expect(await alerts.allTextContents()).toEqual([]);

      // What the screen shows is what the service holds.
      await page.reload();
      await editorOf(page).waitFor({ timeout: STANDING_MS });
      expect(await lines.allTextContents()).toEqual(laid);
      await page.context().close();
    },
    TEST_MS
  );

  test(
    "a folder deleted gives its folder and note back to the top, and a note is trashed, restored and deleted for good",
    async () => {
      const page = await opened("/note");

      await made(page, "filed", "Filed note", ["A line to keep"]);

      const navigator = page.locator("[data-navigator]:visible");
      const folderRow = (id: string): Locator => navigator.locator(`[data-folder="${id}"]`).first();
      const row = navigator.locator('[data-mine] [data-note$="/filed"]').first();

      await row.waitFor({ timeout: STANDING_MS });
      await navigator.locator("[data-new-folder]").first().click();
      await named(page, "Outer");
      await navigator.getByRole("button", { name: "Outer" }).first().waitFor({ timeout: STANDING_MS });

      const outer = (await foldersByName(page)).Outer!.id;

      await fromMenu(folderRow(outer), WORDS.action.new_folder);
      await named(page, "Inner");
      await navigator.getByRole("button", { name: "Inner" }).first().waitFor({ timeout: STANDING_MS });

      const inner = (await foldersByName(page)).Inner!;

      expect(inner.parent).toBe(outer);

      await row.dragTo(folderRow(inner.id).locator(":scope > button[aria-expanded]"));
      await page.getByText(WORDS.status.moved).first().waitFor({ timeout: STANDING_MS });
      expect((await read<{ folder: string | null }>(page, "/notes/filed")).body.folder).toBe(inner.id);

      await fromMenu(folderRow(outer), WORDS.action.delete);

      const question = page.getByRole("alertdialog").or(page.getByRole("dialog")).last();

      await question.getByText(WORDS.question.delete_folder_effect).waitFor({ timeout: STANDING_MS });
      await question.getByRole("button", { name: WORDS.action.delete, exact: true }).click();
      await folderRow(outer).waitFor({ state: "detached", timeout: STANDING_MS });

      const left = await foldersByName(page);

      expect([left.Outer, left.Inner]).toEqual([undefined, { id: inner.id, parent: null }]);
      expect((await read<{ folder: string | null }>(page, "/notes/filed")).body.folder).toBe(inner.id);

      const trash = async (): Promise<void> => {
        await page.locator("[data-note-more]").click();
        await page.getByRole("menuitem", { name: new RegExp(`^${WORDS.action.trash}( |$)`) }).click();
        await page.waitForURL(/\/note$/, { timeout: STANDING_MS });
      };
      const band = page.locator("[data-trash-band]");

      await page.goto(`${stack!.host}/note/filed`);
      await editorOf(page).waitFor({ timeout: STANDING_MS });
      await trash();

      await page.goto(`${stack!.host}/note/filed?trash=1`);
      await band.getByRole("button", { name: WORDS.action.restore, exact: true }).click();
      await page.waitForURL(/\/note\/filed$/, { timeout: STANDING_MS });
      await editorOf(page).getByText("A line to keep", { exact: true }).waitFor({ timeout: STANDING_MS });

      await trash();
      await page.goto(`${stack!.host}/note/filed?trash=1`);
      await band.waitFor({ timeout: STANDING_MS });
      // A note in the trash is read as deleted alone, so it is that read which shows the purge took it.
      expect((await read(page, "/notes/filed?deleted=true")).status).toBe(200);
      await band.getByRole("button", { name: WORDS.action.purge, exact: true }).click();
      await page.getByRole("alertdialog").or(page.getByRole("dialog")).last().getByRole("button", { name: WORDS.action.purge, exact: true }).click();
      await page.waitForURL(/\/note$/, { timeout: STANDING_MS });
      expect((await read(page, "/notes/filed?deleted=true")).status).toBe(404);
      expect((await read(page, "/notes/filed")).status).toBe(404);
      await page.context().close();
    },
    TEST_MS
  );

  test(
    "opens to its link and its member as shared, and to nobody once the share ends",
    async () => {
      // The line every reader of the note finds.
      const line = "Shared plan line";
      const id = "shared-plan";
      const owner = await noteOpened(id, "Shared plan", [line]);
      const editable = (page: Page): Promise<number> => page.locator("[data-note-editor] [contenteditable=true]").count();

      // The share key opens the dialog; a link is made and its address read.
      await owner.getByRole("button", { name: WORDS.action.share, exact: true }).click();

      const dialog = owner.getByRole("dialog");

      await dialog.getByRole("button", { name: CREATE_LINK }).click();

      const address = dialog.locator("input[readonly]");

      await address.waitFor({ timeout: STANDING_MS });

      const link = await address.inputValue();

      expect(link).toContain("/note/share/");

      // The share page opens the note read only, with no format bar, whoever holds the link.
      const holder = await opened(new URL(link).pathname, STRANGER);

      await holder.locator("[data-note-editor]").getByText(line).waitFor({ timeout: STANDING_MS });
      expect(await holder.getByRole("toolbar", { name: WORDS.label.toolbar }).count()).toBe(0);
      expect(await editable(holder)).toBe(0);

      // A member is found in the people directory and the note shared with them, read only.
      await dialog.locator("[data-member-search] input, input[data-member-search]").first().fill("member");
      await owner.getByRole("option", { name: /Member Tester/ }).click();
      await dialog.locator("[data-member-share]").click();
      await dialog.locator(`[data-member="${MEMBER}"]`).getByText("Member Tester").waitFor({ timeout: STANDING_MS });

      // The member finds it in the navigator's shared section, opens it, and reads it read only, named by
      // who shared it.
      const member = await opened("/note", MEMBER);

      await member.locator(`section[aria-label="${WORDS.section.shared}"] li a`).first().click();
      await member.waitForURL(new RegExp(`/note/${id}\\?owner=${OWNER}$`), { timeout: STANDING_MS });
      await member.locator("[data-note-editor]").getByText(line).waitFor({ timeout: STANDING_MS });
      await member.getByText(WORDS.label.read_only).waitFor({ timeout: STANDING_MS });
      await member.locator("[data-note-state]").getByText(/Owner Tester/).waitFor({ timeout: STANDING_MS });
      expect(await editable(member)).toBe(0);
      expect(await member.getByRole("button", { name: WORDS.action.share, exact: true }).count()).toBe(0);
      expect(await member.getByRole("button", { name: WORDS.action.talk, exact: true }).count()).toBe(0);
      expect(await member.locator("[data-bar=agent]").count()).toBe(0);

      // A reader the note is not shared with finds no note at the same address.
      const stranger = await opened(`/note/${id}?owner=${OWNER}`, STRANGER);

      await stranger.getByText(WORDS.status.missing).waitFor({ timeout: STANDING_MS });

      // The owner takes the member off and ends the link: neither opens the note any more.
      await dialog.locator(`[data-member="${MEMBER}"] [data-member-remove]`).click();
      await dialog.locator("[data-no-members]").waitFor({ timeout: STANDING_MS });
      await dialog.getByRole("button", { name: UNSHARE }).last().click();
      await dialog.getByRole("button", { name: CREATE_LINK }).waitFor({ timeout: STANDING_MS });

      await member.reload();
      await member.getByText(WORDS.status.missing).waitFor({ timeout: STANDING_MS });
      await holder.reload();
      await holder.getByText(WORDS.share.missing).waitFor({ timeout: STANDING_MS });

      for (const page of [owner, holder, member, stranger]) await page.context().close();
    },
    TEST_MS
  );
});
