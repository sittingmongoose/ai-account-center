export function frameTimer(gl) {
  const extension = gl.getExtension('EXT_disjoint_timer_query_webgl2');
  if (!extension) return null;
  const query = gl.createQuery();
  if (!query) return null;
  const type = extension.TIME_ELAPSED_EXT;
  let pending = false, rate = 0, drawing = false, retired = false, discard = false;

  function begin() {
    if (retired || drawing) return;
    let duration;
    if (pending) {
      if (!gl.getQueryParameter(query, gl.QUERY_RESULT_AVAILABLE)) return;
      if (!gl.getParameter(extension.GPU_DISJOINT_EXT) && !discard) {
        const ns = gl.getQueryParameter(query, gl.QUERY_RESULT);
        if (Number.isFinite(ns) && ns > 0) duration = ns / 1e6;
      }
      pending = discard = false;
    }
    if (rate++ % 4 === 0) {
      gl.beginQuery(type, query);
      drawing = true;
    }
    return duration;
  }

  function end() {
    if (!drawing) return;
    gl.endQuery(type);
    drawing = false;
    pending = true;
  }

  function reset() {
    discard = pending;
    rate = 0;
  }

  function dispose() {
    if (retired) return;
    end();
    gl.deleteQuery(query);
    retired = true;
  }
  return { begin, end, reset, dispose };
}
