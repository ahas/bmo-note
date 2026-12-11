// The names of the accounts whose notes the reader is shown, as the console's people directory answers
// each key once (bmo-ui `docs/console-bundles.md`, the people directory); a key it answers none for, a key
// it could not be asked, and every key where the console offers no directory, are shown as an unknown person
// with the key. A directory that could not be read is said once.

import { inject, ref } from "vue";

import { CONSOLE_PEOPLE } from "../domain/share";

import type { ConsolePeople } from "../domain/share";

type Say = (key: string) => void;

/** The names of the accounts as `people` answers them, the unknown ones worded by `unknown`; a failed read is said by `say`. */
export function ownerNames(people: ConsolePeople | null, unknown: (key: string) => string, say: Say) {
  const names = ref<Record<string, string>>({});

  const asked = new Set<string>();
  let told = false;

  /** The name of the account `key`, asked of the directory the first time it is named; the unknown person's
   * words until the directory answers. The ask waits for the drawing that named it to end. */
  function nameOf(key: string): string {
    if (people !== null && !asked.has(key)) {
      asked.add(key);
      queueMicrotask(() => {
        void people
          .person(key)
          .then((person) => {
            if (person !== null) names.value = { ...names.value, [key]: person.name };
          })
          .catch(() => {
            if (told) return;

            told = true;
            say("note.error.people_read_failed");
          });
      });
    }

    return names.value[key] ?? unknown(key);
  }

  return { people, nameOf };
}

export function useOwnerNames(unknown: (key: string) => string, say: Say) {
  return ownerNames(inject<ConsolePeople | null>(CONSOLE_PEOPLE, null), unknown, say);
}
