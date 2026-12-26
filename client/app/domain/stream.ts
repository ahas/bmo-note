// The note service's event stream as the screen reads it (`docs/api.md`, 「Events the note service
// publishes」), through the console's relay. The browser resumes it after the last event it read; where
// the service no longer keeps the events since then it refuses the stream, and the screen opens it afresh
// and reads what it shows again.

import { strictStreamReading, useRelayStream } from "bmo-ui/app/domain/relay-stream";

import type { StreamReading } from "bmo-ui/app/domain/relay-stream";

/** One event as the screen reads it: `version` stands on `note.saved`, the version the note was saved at. */
export type NoteStreamEvent = { kind: string; data: { noteId: string; owner: string; thread?: string; version?: number } };

// The kinds the screen reads, each `note.<event>`. They are put together from the event's name, since the
// bundle build reads a dotted string the screen writes whole under the bundle's name as a key of its words.
const STREAM_EVENTS = ["saved", "trashed", "restored", "purged", "shared", "unshared", "commented"] as const;

export const STREAM_KINDS = STREAM_EVENTS.map((event) => `note.${event}` as const);

/** The kind a save of a note's document, its icon or a copy is published under. */
export const SAVED_KIND = `note.${"saved" satisfies (typeof STREAM_EVENTS)[number]}`;

/** The kind a thread's change is published under. */
export const COMMENTED_KIND = `note.${"commented" satisfies (typeof STREAM_EVENTS)[number]}`;

/** Calls `onEvent` with each event while the screen holding it stands, and `onReset` each time it is opened afresh. */
export function useNoteStream(service: string, onEvent: (event: NoteStreamEvent) => void, onReset: () => void): void {
  const read = strictStreamReading(service, STREAM_KINDS) as StreamReading<NoteStreamEvent>;

  useRelayStream(service, { path: "/events", kinds: STREAM_KINDS, read, onEvent, onReset });
}
