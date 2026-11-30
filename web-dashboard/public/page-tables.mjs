// The page tables that live in the runtime, read through the page -> wasm seam
// (readonly/PORT-SEAM-DESIGN.md §2.1): `web-dashboard/leptos/index.html` publishes
// `globalThis.aacWasm` before any page module evaluates, and the canonical JSON (`config/tables/*.json`,
// `crates/aac-views/src/pricing/data.json`) is compiled into the wasm binary, so there is no copy in
// `web-dashboard/public` to drift from its owner.
//
// Call these from a function, never at a module body: the modules below memoise the parsed table so a
// re-render does not cross the boundary twice (rule A1).

/** The parsed canonical table `name`, or a plain error when the runtime has not published it. */
export function pageTable(name) {
  const read = globalThis.aacWasm?.exports?.[name];
  if (typeof read !== 'function') {
    throw new Error(`The dashboard runtime does not export ${name}(); reload the page.`);
  }
  return JSON.parse(read());
}
