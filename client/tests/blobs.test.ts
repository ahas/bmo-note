import { afterEach, describe, expect, mock, test } from "bun:test";

mock.module("bmo-ui/app/domain/relay", () => ({ relayAddress: (service: string, path: string) => `/proxy/${service}${path}` }));

const { ImageRefused, noteBlobSource } = await import("../app/domain/blobs");

// The upload of one image (`docs/design.md`, 「Storage」): a failure says what failed, whether the service
// refused the image or could not be reached, never a bare nothing.

const real = globalThis.fetch;

afterEach(() => {
  globalThis.fetch = real;
});

const image = new Blob(["png"], { type: "image/png" });

describe("an image upload", () => {
  test("names the service's status where it refused the image, a 413 being the store's cap", async () => {
    globalThis.fetch = (async () => new Response("", { status: 413 })) as unknown as typeof fetch;

    const refused = await noteBlobSource("n1").upload(image).catch((error: unknown) => error);

    expect(refused).toBeInstanceOf(ImageRefused);
    expect((refused as ImageRefused).tooLarge).toBe(true);
    expect((refused as ImageRefused).message).toContain("413");
  });

  test("names why where the service could not be reached", async () => {
    globalThis.fetch = (async () => {
      throw new Error("connection refused");
    }) as unknown as typeof fetch;

    const refused = await noteBlobSource("n1").upload(image).catch((error: unknown) => error);

    expect(refused).toBeInstanceOf(ImageRefused);
    expect((refused as ImageRefused).tooLarge).toBe(false);
    expect((refused as ImageRefused).message).toContain("connection refused");
  });
});
