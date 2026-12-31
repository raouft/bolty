// The JSON wire between Bolty's UI hosts and the extension's engine: runtime messages carry
// bytes as base64 and errors as plain objects.

export type WireError = { name: string; message: string };
export type WireResult = { ok: true; value: unknown } | { ok: false; error: WireError };

export function encode(value: unknown): unknown {
  if (value instanceof Uint8Array) {
    let binary = '';
    for (let i = 0; i < value.length; i += 0x8000) {
      binary += String.fromCharCode(...value.subarray(i, i + 0x8000));
    }
    return { $bytes: btoa(binary) };
  }
  if (Array.isArray(value)) {
    return value.map(encode);
  }
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, encode(entry)]));
  }
  return value;
}

export function decode(value: unknown): unknown {
  if (Array.isArray(value)) {
    return value.map(decode);
  }
  if (value && typeof value === 'object') {
    if ('$bytes' in value && typeof value.$bytes === 'string') {
      return Uint8Array.from(atob(value.$bytes), (char) => char.charCodeAt(0));
    }
    return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, decode(entry)]));
  }
  return value;
}

export function wireError(error: unknown): WireError {
  return error instanceof Error ? { name: error.name, message: error.message } : { name: 'Internal', message: String(error) };
}

export function toError({ name, message }: WireError) {
  const error = new Error(message);
  error.name = name;
  return error;
}

// The web app (app.boltymail.com) reaches the extension's engine over one long-lived external port.
/** Pinned by the manifest key (WXT_EXTENSION_KEY), so dev and store builds share it. */
export const EXTENSION_ID = 'onbajhikjmgbniggfpjncbccgkdcpmoh';
export const WEB_PORT = 'bolty.web';
/** Bump when a WebRequest or WebMessage changes shape; the page refuses a mismatched extension. */
export const WEB_PROTOCOL = 5;
/** First extension version speaking WEB_PROTOCOL. Bump both together: the web app won't deploy until the store serves it. */
export const WEB_PROTOCOL_SINCE = '0.3.0';

/** Host calls the page makes besides engine calls. */
export type WebOp = 'core' | 'restartEngine' | 'applyUpdate';

/** `args` are wire-encoded; `method` names the `Core` method for `core`. */
export interface WebRequest {
  id: number;
  op: WebOp;
  method?: string;
  args: unknown[];
}

export type WebMessage =
  | { type: 'hello'; protocol: number; version: string }
  | { type: 'result'; id: number; result: WireResult }
  /** A wire-encoded `CoreEvent`. */
  | { type: 'event'; event: unknown }
  | { type: 'update-ready' };
