// The open note saving itself (`docs/design.md`, 「Editing and saving」): an edit is sent a short moment after it,
// or at once where asked, and another writer's save heard meanwhile is taken into the open document.

import { computed, ref, watch } from "vue";
import { Refusal, Unreachable } from "bmo-ui/app/domain/relay-failure";

import { laidTogether } from "../domain/follow";
import { holdsChange, initialSaveState, missedWhileSaving, nextSaveState, versionOf } from "../domain/save";

import type { ShallowRef } from "vue";
import type { NoteApi, NoteKey } from "../domain/api";
import type { SaveState } from "../domain/save";
import type { NoteStreamEvent } from "../domain/stream";
import type { Note, NoteMeta } from "../../shared/types";

/** What saving asks of the open editor. */
export interface SavingEditor {
  snapshot: () => { doc: Note["doc"]; title: string } | null;
  /** Writes another writer's document into the open one. */
  follow: (doc: Note["doc"]) => void;
}

/** What saving reads of the screen and tells it. */
export interface SavingHooks {
  /** The open note, kept as the service last answered it. */
  note: ShallowRef<Note | null>;
  editor: () => SavingEditor | null;
  /** The latest `note.saved` event to follow, or none where the screen follows none. */
  heard: () => NoteStreamEvent | null;
  /** The note now stands as `meta` on the service. */
  saved: (meta: NoteMeta) => void;
  /** Another writer's save was written into the open document. */
  followed: () => void;
}

export function useSaving(api: NoteApi, key: () => NoteKey, hooks: SavingHooks) {
  const note = hooks.note;
  const state = ref<SaveState>(
    initialSaveState({ id: key().id, owner: key().owner ?? "", title: "", version: 1, createdAt: 0, changedAt: 0, size: 0, deletedAt: null, access: "owner", icon: "", folder: null })
  );
  const retrying = ref(false);
  const changed = computed(() => holdsChange(state.value));

  let debounce: ReturnType<typeof setTimeout> | null = null;
  // The document as the service last held it for this screen, read or saved: what another writer's save and the
  // reader's unsent words were both made from.
  let baseDoc: Note["doc"] | null = null;
  // The follow of another writer's save under way, and whether another save was heard while it ran.
  let following: Promise<void> | null = null;
  let followAgain = false;

  /** Starts from the note as it was just read. */
  function begin(read: Note): void {
    baseDoc = read.doc;
    state.value = initialSaveState(read);
  }

  /** Drops the save waiting to go. */
  function stop(): void {
    if (debounce !== null) clearTimeout(debounce);

    debounce = null;
  }

  function edited(): void {
    state.value = nextSaveState(state.value, { type: "edited" });
    queueSave();
  }

  /** Sends what the editor holds without waiting the moment out. */
  function sendNow(): Promise<void> {
    stop();

    return flush();
  }

  /** Sends what the editor holds a moment from now, the moment starting again with each change. */
  function queueSave(): void {
    if (debounce !== null) clearTimeout(debounce);

    debounce = setTimeout(() => {
      debounce = null;
      void flush();
    }, 800);
  }

  // Another writer's save of the open note — another window, a member, an agent's tool — is taken into it as it is
  // heard: a save of the screen's own is passed over by its version, and one heard while a save of the screen's is
  // on its way is remembered and followed once that save has answered, at once where it came back behind.
  watch(
    () => hooks.heard(),
    (event) => {
      const held = note.value;
      const version = event?.data.version;

      if (event === null || held === null || version === undefined) return;
      if (event.data.noteId !== held.id || event.data.owner !== held.owner) return;
      if (state.value.kind === "saving") {
        state.value = nextSaveState(state.value, { type: "heard", version });

        return;
      }
      if (state.value.kind === "conflict") return;
      if (version <= (versionOf(state.value) ?? 0)) return;

      void followSave();
    }
  );

  /** Takes the note as the service now holds it into the open document, one follow at a time. */
  function followSave(): Promise<void> {
    if (following !== null) {
      followAgain = true;

      return following;
    }

    following = (async () => {
      do {
        followAgain = false;
        await followOnce();
      } while (followAgain);
    })().finally(() => {
      following = null;
    });

    return following;
  }

  /** Reads the note and writes it into the open document where it differs: whole where nothing is unsent, laid
   * under the reader's unsent words block by block otherwise, which then go to the service at the version read.
   * Where the two cannot be laid together, the note stands in conflict for the reader to reload, as before. */
  async function followOnce(): Promise<void> {
    const held = note.value;
    let found: Note;

    if (held === null || baseDoc === null) return;

    try {
      found = await api.read(key(), { opened: false, trashed: false });
    } catch {
      return;
    }

    if (state.value.kind === "saving") state.value = nextSaveState(state.value, { type: "heard", version: found.version });
    if (note.value !== held || state.value.kind === "saving" || state.value.kind === "conflict") return;
    if (found.version <= (versionOf(state.value) ?? 0)) return;

    const unsent = holdsChange(state.value);
    const mine = unsent ? (hooks.editor()?.snapshot()?.doc ?? null) : null;
    const next = mine === null ? found.doc : laidTogether(baseDoc, mine, found.doc);

    if (next === null) {
      state.value = nextSaveState(state.value, { type: "conflict", note: found });

      return;
    }

    hooks.editor()?.follow(next);
    baseDoc = found.doc;
    note.value = { ...found, doc: held.doc };
    state.value = nextSaveState(state.value, { type: "followed", meta: found, unsent });
    hooks.saved(found);
    hooks.followed();

    if (unsent) queueSave();
  }

  /** Sends what the editor holds, naming the version it was made from (`docs/api.md`, 「Notes」). */
  async function flush(): Promise<void> {
    const held = note.value;

    if (held === null || !holdsChange(state.value)) return;

    const before = state.value;

    state.value = nextSaveState(before, { type: "flush" });

    if (state.value === before) return;

    const taken = hooks.editor()?.snapshot() ?? null;

    try {
      const meta = await api.save(key(), {
        version: versionOf(state.value) ?? held.version,
        doc: taken?.doc
      });

      const missed = missedWhileSaving(state.value, meta);

      note.value = { ...held, ...meta, doc: held.doc };
      baseDoc = taken?.doc ?? baseDoc;
      state.value = nextSaveState(state.value, { type: "answered", meta });
      hooks.saved(meta);
      if (missed) void followSave();
    } catch (error) {
      if (error instanceof Refusal && error.status === 409 && typeof error.data.note === "object" && error.data.note !== null) {
        // Another writer saved first: the change is laid on what they saved and sent again.
        state.value = nextSaveState(state.value, { type: "behind" });
        void followSave();
      } else if (error instanceof Unreachable) {
        state.value = nextSaveState(state.value, { type: "unreachable" });
      } else {
        const code = error instanceof Refusal ? error.code : "failed";

        state.value = nextSaveState(state.value, { type: "refused", code });
      }
    }
  }

  async function retry(): Promise<void> {
    if (state.value.kind === "conflict" || retrying.value) return;

    retrying.value = true;
    state.value = nextSaveState(state.value, { type: "edited" });

    try {
      await flush();
    } finally {
      retrying.value = false;
    }
  }

  return { state, changed, retrying, begin, edited, flush, sendNow, retry, stop };
}
