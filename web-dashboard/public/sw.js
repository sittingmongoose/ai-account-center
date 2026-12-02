// The app shell's service worker (DESIGN-MOBILE.md 6.5): offline and fast start. A service worker must start from a
// script, so this is all that stays JavaScript: the worker itself is Rust (crates/aac-sw), compiled to WebAssembly.
// The build writes sw-runtime.js (wasm-bindgen's glue with the module inlined: the worker decides synchronously, in
// its first fetch, which requests it answers, so the module is not fetched) and stamps the shell build id and the
// precache list (every address the installed app needs offline) below.
var BUILD_ID = '__AAC_BUILD_ID__';
var PRECACHE = [/*__AAC_PRECACHE__*/];
importScripts('./sw-runtime.js');
wasm_bindgen.initSync({ module: aacSwModule() });
wasm_bindgen.start(BUILD_ID, PRECACHE);
