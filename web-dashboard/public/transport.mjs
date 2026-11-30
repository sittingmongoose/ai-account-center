// How this browser reaches the dashboard, and the sign-in card's network note.
//
// The words live in the runtime: `config/words/transport.json` is the one owner and
// `web-dashboard/leptos/src/transport.rs` compiles it in, so nothing here carries a sentence that could drift from the
// card's. Read them inside a function, never at a module body (rule A1 of `readonly/PORT-SEAM-DESIGN.md`): this module
// is imported by `frame-session.mjs` before the runtime starts, so a table read at the top would throw.
//
// Which note wins stays here: it is a branch over three keys with no words of its own.

let words = null;

/** The runtime's words, parsed once. */
function transportWords() {
  const exports = globalThis.aacWasm?.exports;
  if (typeof exports?.transportWordsJson !== 'function') {
    throw new Error('The dashboard runtime does not export transportWordsJson(); reload the page.');
  }
  words ??= JSON.parse(exports.transportWordsJson());
  return words;
}

/** How this browser reaches the dashboard: https, loopback (this computer) or plain http on the network. */
export function transportOf(protocol, hostname) {
  if (protocol === 'https:') return 'https';
  const host = String(hostname || '').replace(/^\[|\]$/g, '').toLowerCase();
  if (host === 'localhost' || host === '::1' || /^127\./.test(host)) return 'loopback';
  return 'http';
}

/** The address label: `HTTPS to 192.168.50.136`, `This computer, localhost:8080`, `Plain HTTP to NAS1`, or '' for a transport the words do not name. */
export function transportText(transport, host) {
  const label = transportWords().labels?.[transport];
  // A replacer function, so a host that carries `$&` cannot rewrite the label.
  return typeof label === 'string' ? label.replace('{host}', () => String(host ?? '')) : '';
}

/** The note for an address on the trusted local network (accounts-view shows it beside the trust switch). */
export function trustedNote() {
  return transportWords().trusted;
}

/**
 * The sign-in card's network note. `check` is GET /api/auth/check ({ secureTransport, trustedLocalNetwork,
 * connection: { trusted } }); without it the note follows the address alone.
 */
export function transportNote(transport, check = null) {
  const { notes, trusted } = transportWords();
  if (transport === 'https') return notes.https;
  if (transport === 'loopback') return notes.loopback;
  if (check?.connection?.trusted === true) return trusted;
  if (check?.trustedLocalNetwork === true) return notes.untrusted;
  if (check && check.trustedLocalNetwork === false) return notes.plainTrustOff;
  return notes.plain;
}
