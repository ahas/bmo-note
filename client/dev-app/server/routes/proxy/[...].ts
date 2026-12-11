// The dev relay: /proxy/<service>/<path...> forwarded to the service on its loopback port with the
// development credential and a reader, the headers the console would set on every call. The reader is the
// one the browser names with the dev host's reader cookie, else the fixed development one, so a browser
// test can act as each account a note is shared between. The bundle's manifest names no other service under
// `calls`, so the relay carries the note service alone and answers 404 for any other. Nothing of a deployment's
// tokens stands here; the values come from the environment the host runs with, and a relay started without the
// note service's address and token answers 500 naming them.

/** The cookie a browser names the reader by; the dev host's own, never the console's. */
const READER_COOKIE = "bmo-dev-reader";

const ADDRESS = process.env.BMO_DEV_NOTE_ADDRESS;
const TOKEN = process.env.BMO_DEV_NOTE_TOKEN;

export default defineEventHandler(async (event) => {
  const asked = /^\/proxy\/([^/]+)/.exec(event.path)?.[1];

  if (asked !== "note") throw createError({ statusCode: 404, statusMessage: `the dev relay carries no service named ${asked ?? "(none)"}` });

  if (!ADDRESS || !TOKEN) throw createError({ statusCode: 500, statusMessage: "BMO_DEV_NOTE_ADDRESS and BMO_DEV_NOTE_TOKEN must both be set for the dev relay" });

  const service = { address: ADDRESS, token: TOKEN };
  const rest = event.path.replace(/^\/proxy\/[^/]+/, "");
  const response = await fetch(`${service.address}${rest}`, {
    method: event.method,
    headers: {
      authorization: `Bearer ${service.token}`,
      "owner-key": getCookie(event, READER_COOKIE) || (process.env.BMO_DEV_OWNER_KEY ?? "1"),
      "owner-role": process.env.BMO_DEV_OWNER_ROLE ?? "member",
      ...(event.headers.get("content-type") ? { "content-type": String(event.headers.get("content-type")) } : {})
    },
    // The body rides through as the bytes the caller sent, as the console's relay does; reparsing it
    // here would rewrite what the service is asked to read.
    body: event.method === "GET" || event.method === "HEAD" ? undefined : (await readRawBody(event, false)) ?? undefined
  });

  const type = response.headers.get("content-type") ?? "application/json";

  // The event stream rides through open, as the console relays it.
  if (type.includes("text/event-stream")) {
    return new Response(response.body, { status: response.status, headers: { "content-type": type } });
  }

  const body = await response.arrayBuffer();

  // A call the service ends without a body — a stored image's 204 — stands with its own content type.
  if (body.byteLength === 0) {
    return new Response(null, { status: response.status });
  }

  return new Response(body, {
    status: response.status,
    headers: { "content-type": type }
  });
});
