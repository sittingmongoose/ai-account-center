const icons = {
  lens: 'M17 10A7 7 0 1 1 3 10A7 7 0 0 1 17 10M15 15L21 21 M7 10H13 M10 7V13',
  cube: 'M12 2 19 6 12 10 5 6Z M5 6V14L12 18 19 14V6 M12 10V18 M4 15 2 17 12 22 22 17 20 15',
  close: 'M6 6 18 18 M6 18 18 6',
  back: 'M15 5 8 12 15 19',
  next: 'M9 5 16 12 9 19',
  menu: 'M6 9 12 15 18 9',
  settings: 'M3 6H8 M12 6H21 M8 4V8 M3 12H15 M19 12H21 M15 10V14 M3 18H9 M13 18H21 M9 16V20',
  track: 'M3 8V5Q3 3 5 3H8 M16 3H19Q21 3 21 5V8 M21 16V19Q21 21 19 21H16 M8 21H5Q3 21 3 19V16 M9 9V11 M15 9V11 M9 15Q12 18 15 15',
  replay: 'M4 10A8 8 0 1 1 5 17 M4 4V10H10 M11 9V15L15 12Z',
  details: 'M4 5H20V19H4Z M4 10H20 M10 10V19',
  grid: 'M4 3V21 M12 3V21 M20 3V21 M3 4H21 M3 12H21 M3 20H21',
  style: 'M3 8 12 3 21 8 12 13Z M3 12 12 17 21 12 M3 16 12 21 21 16',
  fx: 'M10 3C10 9 8 12 2 12Q10 12 10 21Q10 12 18 12Q10 12 10 3Z M19 2V8 M16 5H22 M19 16V21 M16.5 18.5H21.5',
  fold: 'M5 3H19L17 12H3Z M3 12 6 20H21L17 12 M6 16H17',
  expand: 'M8 3H3V8 M16 3H21V8 M3 16V21H8 M21 16V21H16 M12 8A4 4 0 1 0 12 16A4 4 0 1 0 12 8',
  collapse: 'M3 8H8V3 M16 3V8H21 M3 16H8V21 M21 16H16V21',
  tour: 'M12 2A10 10 0 1 0 12 22A10 10 0 1 0 12 2 M10 7.7V16.3L16.5 12Z',
  pause: 'M12 2A10 10 0 1 0 12 22A10 10 0 1 0 12 2 M9.5 8V16 M14.5 8V16',
  muted: 'M3 9H7L12 5V19L7 15H3Z M16 9L22 15 M16 15L22 9',
  sound: 'M3 9H7L12 5V19L7 15H3Z M15 8Q19 12 15 16 M18 5Q25 12 18 19',
};

function icon(key) {
  return '<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="' + icons[key] + '"/></svg>';
}

function button(id, glyph, caption, short = false) {
  return '<button data-ui="' + id + '" aria-label="' + caption + '" title="' + caption + '">' + icon(glyph)
    + (short ? '' : '<span>' + caption + '</span>') + '</button>';
}

function field(id, caption, glyph, options = []) {
  return '<label class="hx-choice" data-choice="' + id + '">' + (glyph ? icon(glyph) : '')
    + '<span></span>' + icon('menu') + '<select data-ui="' + id + '" aria-label="' + caption + '">'
    + options.map(([v, word]) => '<option value="' + v + '">' + word + '</option>').join('')
    + '</select></label>';
}

function slider(id, caption, min, max, step = 1) {
  return '<label class="hx-slide"><span>' + caption + '</span><input type="range" data-ui="' + id
    + '" min="' + min + '" max="' + max + '" step="' + step + '"><output></output></label>';
}

export function panel(page) {
  const dialog = document.createElement('dialog');
  const analytics = page === 'analytics';
  dialog.className = 'hx';
  dialog.setAttribute('aria-label', (analytics ? 'Analytics' : 'Home') + ' hologram');
  dialog.innerHTML = `
    <canvas data-ui="canvas" aria-label="3D model. Swipe up or down for charts, flick sideways to spin, hold then drag to look around, or tap a reading."></canvas>
    <div class="hx-grid paper-grid" aria-hidden="true"></div>
    <div class="hx-loading" data-ui="metalLoading" role="status" hidden>Preparing landscape…</div>
    <div class="hx-hinge" aria-hidden="true"></div>
    <div class="hx-ui">
      <div class="hx-top">
        <div class="hx-brand">${icon('cube')}<b>${analytics ? 'Analytics' : 'Home'}</b><span data-ui="modeLabel"></span></div>
        ${button('tour', 'tour', 'Play tour')}
        ${button('expand', 'expand', 'Expand reading')}
        ${button('sound', 'muted', 'Enable sound', true)}
        ${button('track', 'track', 'Track')}
        ${button('calibrate', 'settings', 'Recalibrate')}
        ${button('exit', 'close', 'Exit')}
      </div>
      <div class="hx-depth" data-ui="depth" hidden>
        <div data-ui="depthHelp"></div>
        <div class="hx-parallax">
          <input data-ui="depthSide" type="range" aria-label="Preview eye position" min="-70" max="70" value="0">
          <div data-ui="depthTrace" aria-hidden="true" hidden><i data-ui="headDot"></i></div>
        </div>
        <div>
          <button data-ui="depthEye" aria-label="Change viewing eye">Both eyes</button>
          <button data-ui="depthRaise">Raise</button>
          <button data-ui="depthCenter">Recenter</button>
          <button data-ui="depthMirror">Reverse</button>
          <button data-ui="depthReturn">Back to chart</button>
        </div>
      </div>
      <div class="hx-title">
        <div class="hx-charts">
          ${button('before', 'back', 'Previous chart', true)}
          ${field('exhibit', 'Exhibit')}
          ${button('after', 'next', 'Next chart', true)}
        </div>
        <div class="hx-progress" data-ui="position" aria-hidden="true"></div>
        <div class="hx-fresh" data-ui="fresh" role="status"></div>
        <output data-ui="cadence" hidden></output>
      </div>
      <div class="hx-notice" data-ui="notice" role="status"></div>
      <div class="hx-notice" data-ui="audioStatus" role="status" hidden></div>
      <div class="hx-spacer">
        <span class="hx-dial-tip" data-ui="dialTip">Select a crystal to set the hour</span>
        ${button('closeup','lens','Close-up')}
      </div>
      <div class="hx-empty" data-ui="empty" hidden></div>
      <nav class="hx-keys" data-ui="keyBar" aria-label="Model shares" hidden></nav>
      <button class="hx-hour" data-ui="hourSummary" hidden>
        <span data-ui="hourInterval"></span><b data-ui="hourCost"></b><span data-ui="hourMetric"></span>
      </button>
      <div class="hx-week" data-ui="weekStrip" role="group" aria-label="Day of week" hidden>
        ${['Mon','Tue','Wed','Thu','Fri','Sat','Sun'].map((day,row)=>`<button data-row="${row}">${day}</button>`).join('')}
      </div>
      <div class="hx-heat" data-ui="heatBar" hidden>
        <div role="group" aria-label="Hourly view">
          <button data-ui="day">Bars</button>
          <button data-ui="dial">Dial</button>
          <button data-ui="map">Week</button>
          <button data-ui="city">City</button>
        </div>
        ${field('weekday', 'Day of week')}
        ${field('hour', 'Local hour')}
        <button data-ui="peak"><i aria-hidden="true"></i><span>Peak</span></button>
      </div>
      <div class="hx-dock">
        <div class="hx-value">
          ${button('prev', 'back', 'Previous reading', true)}
          <div class="hx-figure">
            <div class="hx-meta"><i data-ui="dot"></i><span data-ui="count"></span><span data-ui="state"></span></div>
            <div class="hx-reading" aria-live="polite"><b data-ui="value"></b>${field('item', 'Reading')}</div>
          </div>
          ${button('next', 'next', 'Next reading', true)}
        </div>
        <button data-ui="more" class="hx-note" aria-label="Reading details"><span></span>${icon('next')}</button>
        <div class="hx-tools">
          ${button('replay', 'replay', 'Replay')}
          ${field('style', 'Style', 'style', [['cinematic', 'Cinematic'], ['sculpted', 'Sculpted'], ['mechanical', 'Mechanical'], ['holographic', 'Holographic']])}
          ${field('fx', 'Effects', 'fx', [['live', 'Live FX'], ['intro', 'Intro FX'], ['off', 'FX off']])}
          ${field('grid', 'Grid', 'grid', [['lines', 'Lines'], ['dots', 'Dots'], ['off', 'Off']])}
          ${button('inspect', 'details', analytics ? 'Filters & page' : 'Full page')}
        </div>
      </div>
    </div>
    <div class="hx-wake" data-ui="wake" aria-hidden="true" hidden></div>
    <div data-ui="curtain" class="hx-curtain" hidden></div>
    <section class="hx-sheet" data-ui="sheet" aria-label="Hologram controls" hidden>
      <div class="hx-sheet-top"><h2 data-ui="heading"></h2>${button('done','close','Done')}</div>
      <div data-ui="settings">
        <div class="hx-pair">${field('mode', 'Display', 'fold', [['flat','Flat preview'],['duo','Folded Duo']])}
          <button data-ui="center">Recenter</button>
        </div>
        <button data-ui="depthCheck">Check depth on the fold</button>
        <details data-ui="windowCalibration" hidden><summary>Flat screen webcam calibration</summary>
          <p>Measure the visible 3D area from left to right. Sit centered at your usual distance with the camera parallel to the screen. Enter both measurements to use this view with Track. Clear either for the flat preview.</p>
          <label class="hx-slide"><span>View width</span><input class="field-input" type="number" inputmode="decimal" min="1" max="10000" step="any" data-ui="windowWidth"><span>mm</span></label>
          <label class="hx-slide"><span>Eyes to screen</span><input class="field-input" type="number" inputmode="decimal" min="180" max="1500" step="any" data-ui="windowDistance"><span>mm</span></label>
          <p data-ui="windowStatus" role="status"></p>
        </details>
        <fieldset class="hx-audio">
          <legend>Sound</legend>
          <label><input type="checkbox" data-ui="music"> Music</label>
          <label><input type="checkbox" data-ui="ambience"> Environment</label>
          <label><input type="checkbox" data-ui="sounds"> Interactions</label>
          <p data-ui="audioError" role="status" hidden></p>
        </fieldset>
        <p>Stand the upper half upright with the fold running left to right. Align the blue guide with the crease. Center your face, then tap Track.</p>
        <p data-ui="hingeHint"></p>
        <div data-ui="handOptions" hidden>
          <label><input type="checkbox" data-ui="gestures"> Hand gestures while tracking</label>
          <p>Tap Track. Point with your index finger, then curl and straighten it to select. Flick sideways to spin. Pinch and drag to turn or lift. Hold a still pinch to replay.</p>
          <p>Spread both hands to open a reading. Bring them together to close it. Sweep one open palm left or right to switch charts.</p>
          <p data-ui="handError" role="status" hidden></p>
        </div>
        <div class="hx-pair">
          <label><input type="checkbox" data-ui="auto"> Follow hinge</label>
          ${field('camera', 'Camera panel', '', [['top','Upper camera'],['floor','Lower camera']])}
        </div>
        ${slider('angle', 'Opening', 90, 150)}
        ${slider('hinge', 'Crease', 40, 60, 0.1)}
        ${slider('stripMm', 'Hidden strip', 0, 6, 0.1)}
        <details><summary>Display and viewpoint</summary>
          <p>Use the physical size of the visible canvas. The default is the full Duo inner display. Swipe up or down for charts, flick sideways to spin or spread two fingers to open a reading. Hold then drag to adjust your viewpoint.</p>
          ${slider('widthMm', 'Width', 80, 190, 0.1)}
          ${slider('heightMm', 'Height', 95, 220, 0.1)}
          ${slider('cameraMm', 'Lens to fold', 0, 130, 0.5)}
          <div data-ui="nativeLens">
            ${field('viewingEye', 'Viewing eye', '', [['auto','Auto eye'],['right','Right eye'],['left','Left eye'],['both','Both eyes']])}
            <p>Start with Both eyes at your usual seated height. Auto follows a sustained wink.</p>
            ${slider('trim', 'Hinge adjustment', -6, 6, 0.1)}
            ${slider('rangeScale', 'Camera distance scale', 80, 120)}
            <p>Leave this at 100% unless the measured distance from the lens to your eyes is off. It corrects all three axes.</p>
            <p>The adjustment adds to the live hinge angle. Change camera range only if the measured eye distance is off.</p>
          </div>
          <p>Viewpoint in millimetres from the middle of the crease. Positive side moves right, height is above the lower display and distance is toward you.</p>
          ${slider('eyeX', 'Side', -70, 70)}
          ${slider('eyeY', 'Height', 180, 380)}
          ${slider('eyeZ', 'Distance', 240, 490)}
          <label><input type="checkbox" data-ui="mirror"> Reverse horizontal tracking</label>
          <button data-ui="reset">Reset calibration</button>
        </details>
        <fieldset class="hx-audio hx-display">
          <legend>Dynamic range</legend>
          <label><input type="checkbox" data-ui="hdr"> HDR highlights</label>
          <output data-ui="hdrStatus" role="status">Standard range</output>
          <div data-ui="hdrOptions" hidden>
            ${slider('brilliance','Intensity',0,100)}
            <p>Adjust bright reflections and light sources. The Duo app follows the display’s available range. The browser uses a conservative limit.</p>
          </div>
        </fieldset>
        <fieldset data-ui="nativeOptions" class="hx-audio hx-display" hidden>
          <legend>Metal rendering</legend>
          <label><input type="checkbox" data-ui="tabletop" checked> Frame the folded scene on the glass</label>
          ${field('resolve', 'Render resolution', '', [['auto', 'Adaptive'], ['adaptiveTemporal', 'Adaptive + MetalFX Temporal'], ['native', 'Full resolution'], ['spatial', 'MetalFX Spatial · 75%'], ['temporal', 'MetalFX Temporal · 75%']])}
          <output data-ui="nativeStatus" role="status"></output>
          <p>Adaptive adjusts resolution with GPU load. Adaptive + MetalFX Temporal reconstructs each panel from its own recent frames. The two fixed MetalFX options render at 75% width and height.</p>
        </fieldset>
        <details><summary>Frame pacing</summary>
          <label><input type="checkbox" data-ui="sustain" checked> Keep Live FX at full speed</label>
          <p>Motion and tracking use the fastest available cadence. Turn this off to limit idle effects to 30 fps and save power. The system and browser can limit refresh.</p>
          <label><input type="checkbox" data-ui="diagnostics"> Show frame rate on stage</label>
          <p>The iPhone app counts presented frames in Metal. The browser counts frame submissions. The 95th percentile shows the interval most frames stayed under.</p>
        </details>
        <p data-ui="privacy"></p><output class="hx-stats" data-ui="stats"></output>
      </div>
      <div data-ui="detail">
        <h3 data-ui="fullLabel"></h3>
        <strong data-ui="fullValue"></strong>
        <p data-ui="fullNote"></p>
        <p data-ui="exhibitNote"></p>
        <div class="hx-keys hx-key-list" data-ui="keyList" role="group" aria-label="All model shares" hidden></div>
        <button data-ui="account">Account details</button>
        <div data-ui="filters">
          <div class="hx-pair">
            ${field('range','Range','',[['24h','24 hours'],['7d','7 days'],['30d','30 days'],['90d','90 days'],['month','This month'],['all','All time'],['custom','Calendar…']])}
            ${field('provider','Provider')}
          </div>
          <div class="hx-pair">
            ${field('measure','Chart measure','',[['tokens','Tokens'],['cost','Cost']])}
            <button data-ui="split">Split trend</button>
            <button data-ui="cache">Show cache</button>
          </div>
          <div class="hx-pair">
            <button data-ui="focus">Focus account</button><button data-ui="compare">Compare</button>
          </div>
          <button data-ui="fullPage">All filters, calendars and details</button>
        </div>
      </div>
    </section>`;
  const ui = Object.fromEntries([...dialog.querySelectorAll('[data-ui]')].map(el => [el.dataset.ui, el]));
  ui.filters.hidden = !analytics;
  const choices = [...dialog.querySelectorAll('select')];
  const refreshChoice = el => {
    el.parentElement.querySelector('span').textContent = el.selectedOptions[0]?.textContent || 'No readings';
  };
  const choose = (el, value, options) => {
    if (options) {
      const current = el.options;
      if (current.length !== options.length || options.some(([v, text], i) => current[i].value !== v || current[i].textContent !== text)) {
        el.replaceChildren(...options.map(([v, text]) => new Option(text, v)));
      }
    }
    el.value = value;
    refreshChoice(el);
  };
  for (const el of choices) {
    refreshChoice(el);
    el.addEventListener('change', () => refreshChoice(el));
  }
  function toggle(key, active) {
    const el = ui[key];
    if (key === 'sound') {
      const name = active ? 'Mute sound' : 'Enable sound';
      el.setAttribute('aria-pressed', String(active));
      el.setAttribute('aria-label', name);
      el.title = name;
      el.querySelector('path').setAttribute('d', icons[active ? 'sound' : 'muted']);
      return;
    }
    const name = key === 'tour' ? (active ? 'Pause tour' : 'Play tour') : (active ? 'Close reading' : 'Expand reading');
    if (el.getAttribute('aria-pressed') === String(active)) return;
    el.setAttribute('aria-pressed', String(active));
    el.setAttribute('aria-label', name);
    el.title = name;
    el.querySelector('path').setAttribute('d', icons[active ? key === 'tour' ? 'pause' : 'collapse' : key]);
    el.querySelector('span').textContent = key === 'tour' ? active ? 'Pause' : 'Tour' : active ? 'Close' : 'Expand';
    dialog.dataset[key] = String(active);
  }
  function amount(text = ui.value.textContent) {
    const { value } = ui;
    value.textContent = value.title = text;
    delete value.dataset.tight;
    for (const room of ['shared', 'whole']) {
      if (value.scrollWidth <= value.clientWidth && value.scrollHeight <= value.clientHeight * 1.25) break;
      value.dataset.tight = room;
    }
  }
  toggle('tour', false);
  toggle('expand', false);
  return { dialog, ui, choose, toggle, amount };
}
