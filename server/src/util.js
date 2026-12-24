// Small things: answers, checks of what came in, and hashes.

export class Refused extends Error {
  constructor(status, reason) {
    super(reason);
    this.status = status;
    this.reason = reason;
  }
}

export function answer(body, status = 200) {
  return Response.json(body, {
    status,
    headers: { "cache-control": "no-store" },
  });
}

const encoder = new TextEncoder();

function hex(bytes) {
  return [...new Uint8Array(bytes)]
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join("");
}

export async function hash(text) {
  return hex(await crypto.subtle.digest("SHA-256", encoder.encode(text)));
}

export function random(bytes) {
  return hex(crypto.getRandomValues(new Uint8Array(bytes)));
}

/** Compares two hashes without telling by the time where they differ. */
export function same(a, b) {
  if (a.length !== b.length) return false;
  let differs = 0;
  for (let i = 0; i < a.length; i++) {
    differs |= a.charCodeAt(i) ^ b.charCodeAt(i);
  }
  return differs === 0;
}

/** The body as an object, up to `most` bytes. */
export async function read(request, most) {
  const announced = Number(request.headers.get("content-length") ?? 0);
  if (announced > most) throw new Refused(413, "too_large");
  const bytes = await request.arrayBuffer();
  if (bytes.byteLength > most) throw new Refused(413, "too_large");
  let body;
  try {
    body = JSON.parse(new TextDecoder().decode(bytes));
  } catch {
    throw new Refused(400, "not_json");
  }
  if (body === null || typeof body !== "object" || Array.isArray(body)) {
    throw new Refused(400, "not_json");
  }
  return body;
}

/** A line of text without control or direction marks. */
export function line(value, most) {
  if (typeof value !== "string") return null;
  const text = value.replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, "").trim();
  return text && text.length <= most ? text : null;
}

export function isKey(value) {
  return typeof value === "string" && /^[0-9a-f]{64}$/.test(value);
}

// Letters that can't be taken for one another.
const LETTERS = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

export function letters(count) {
  const bytes = crypto.getRandomValues(new Uint8Array(count));
  return [...bytes].map((byte) => LETTERS[byte % LETTERS.length]).join("");
}
