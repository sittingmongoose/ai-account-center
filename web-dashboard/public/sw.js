var BUILD_ID = '__AAC_BUILD_ID__';
var PRECACHE = [/*__AAC_PRECACHE__*/];
importScripts('./sw-runtime.js');
wasm_bindgen.initSync({ module: aacSwModule() });
wasm_bindgen.start(BUILD_ID, PRECACHE);
