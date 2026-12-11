import { describe, expect, test } from "bun:test";

import { readEvent } from "../app/domain/stream";

// The event stream as a screen reads it (`docs/api.md`, 「Events the note service publishes」): a message
// that does not read is an Error naming the service, its kind and its `lastEventId`, never an event passed over.

const message = (type: string, data: string, lastEventId = "1767225600001") => ({ type, data, lastEventId });

describe("readEvent", () => {
  test("takes the kind from the message and the data from the envelope", () => {
    const body = JSON.stringify({ id: 1, kind: "note.saved", at: 1, data: { noteId: "n1", owner: "7", version: 3 } });

    expect(readEvent("note", message("note.saved", body))).toEqual({ kind: "note.saved", data: { noteId: "n1", owner: "7", version: 3 } });
  });

  test("names the service, the kind and the last event id of a message that does not read", () => {
    for (const given of [message("note.saved", "{not json"), message("note.saved", JSON.stringify({ kind: "note.saved" })), message("note.saved", JSON.stringify({ data: [] })), message("note.saved", "null")]) {
      expect(() => readEvent("note", given)).toThrow(/the note stream sent an event that does not read: kind note\.saved, lastEventId 1767225600001/u);
    }
  });

  test("refuses a kind the screen does not listen for", () => {
    expect(() => readEvent("note", message("note.filed", JSON.stringify({ data: { noteId: "n1" } })))).toThrow("the kind is none the screen listens for");
  });
});
