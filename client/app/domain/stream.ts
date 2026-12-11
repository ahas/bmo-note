// The note service's event stream as the screen reads it (`docs/api.md`, 「Events the note service
// publishes」), through the console's relay. The browser resumes it after the last event it read; where
// the service no longer keeps the events since then it refuses the stream, and the screen opens it afresh
// and reads what it shows again.

import { onBeforeUnmount, onMounted } from "vue";
import { relayAddress } from "bmo-ui/app/domain/relay";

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

/** The event a stream message carries; one that does not read is an Error naming the service, its kind and its `lastEventId`. */
export function readEvent(service: string, message: Pick<MessageEvent<string>, "type" | "data" | "lastEventId">): NoteStreamEvent {
  const unread = (why: string, cause?: unknown): Error =>
    new Error(`the ${service} stream sent an event that does not read: kind ${message.type}, lastEventId ${message.lastEventId}: ${why}`, { cause });

  if (!(STREAM_KINDS as readonly string[]).includes(message.type)) throw unread("the kind is none the screen listens for");

  let envelope: unknown;

  try {
    envelope = JSON.parse(message.data);
  } catch (why) {
    throw unread("its body is not JSON", why);
  }

  const data = envelope !== null && typeof envelope === "object" ? (envelope as { data?: unknown }).data : undefined;

  if (data === null || typeof data !== "object" || Array.isArray(data)) throw unread("its `data` is not an object");

  return { kind: message.type, data: data as NoteStreamEvent["data"] };
}

// How long a stream the service refused waits before it is opened afresh.
const REOPEN_MS = 3_000;

/** Calls `onEvent` with each event while the screen holding it stands, and `onReset` each time it is opened afresh. */
export function useNoteStream(service: string, onEvent: (event: NoteStreamEvent) => void, onReset: () => void): void {
  let source: EventSource | null = null;
  let reopening: ReturnType<typeof setTimeout> | null = null;
  let standing = false;

  function read(message: MessageEvent<string>): void {
    onEvent(readEvent(service, message));
  }

  function open(): void {
    source = new EventSource(relayAddress(service, `/events?kinds=${STREAM_KINDS.join(",")}`));

    for (const kind of STREAM_KINDS) source.addEventListener(kind, read);

    source.onerror = () => {
      if (source?.readyState !== EventSource.CLOSED || !standing) return;

      source = null;
      reopening = setTimeout(() => {
        reopening = null;

        if (!standing) return;

        open();
        onReset();
      }, REOPEN_MS);
    };
  }

  onMounted(() => {
    standing = true;
    open();
  });

  onBeforeUnmount(() => {
    standing = false;

    if (reopening !== null) clearTimeout(reopening);

    reopening = null;
    source?.close();
    source = null;
  });
}
