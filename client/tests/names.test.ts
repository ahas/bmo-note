import { describe, expect, test } from "bun:test";

import { ownerNames } from "../app/composables/useOwnerNames";

import type { ConsolePeople } from "../app/domain/share";

// The names of the accounts whose notes the reader is shown: the directory's name where it answers one, the
// unknown person's words with the key where it answers none, cannot be asked or is not offered.

const unknown = (key: string) => `Unknown person (${key})`;
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

const people: ConsolePeople = {
  search: async () => [],
  person: async (user) => {
    if (user === "broken") throw new Error("the directory is down");

    return user === "7" ? { user, name: "Kim", organization: "Lab", jobTitle: "Engineer" } : null;
  }
};

describe("ownerNames", () => {
  test("shows the directory's name once it answers, and an unknown person with the key where it answers none", async () => {
    const said: string[] = [];
    const { nameOf } = ownerNames(people, unknown, (key) => said.push(key));

    expect(nameOf("7")).toBe("Unknown person (7)");
    expect(nameOf("u9")).toBe("Unknown person (u9)");

    await settle();

    expect(nameOf("7")).toBe("Kim");
    expect(nameOf("u9")).toBe("Unknown person (u9)");
    expect(said).toEqual([]);
  });

  test("says once that the directory could not be read, and keeps naming the key as unknown", async () => {
    const said: string[] = [];
    const { nameOf } = ownerNames(people, unknown, (key) => said.push(key));

    nameOf("broken");
    nameOf("also-broken");
    await settle();

    expect(nameOf("broken")).toBe("Unknown person (broken)");
    expect(said).toEqual(["note.error.people_read_failed"]);
  });

  test("names every key an unknown person where the console offers no directory", () => {
    const { nameOf } = ownerNames(null, unknown, () => {});

    expect(nameOf("7")).toBe("Unknown person (7)");
  });
});
