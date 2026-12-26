import { keepKeyboard } from './assist.js';

const icons = {
  lens: 'M17 10A7 7 0 1 1 3 10A7 7 0 0 1 17 10M15 15L21 21 M7 10H13 M10 7V13',
  overview: 'M17 10A7 7 0 1 1 3 10A7 7 0 0 1 17 10M15 15L21 21 M7 10H13',
  close: 'M6 6 18 18 M6 18 18 6',
  back: 'M15 5 8 12 15 19',
  next: 'M9 5 16 12 9 19',
  menu: 'M6 9 12 15 18 9',
  more: 'M5 11.2A.8 .8 0 1 0 5.01 11.2Z M12 11.2A.8 .8 0 1 0 12.01 11.2Z M19 11.2A.8 .8 0 1 0 19.01 11.2Z',
  settings: 'M3 6H8 M12 6H21 M8 4V8 M3 12H15 M19 12H21 M15 10V14 M3 18H9 M13 18H21 M9 16V20',
  track: 'M3 8V5Q3 3 5 3H8 M16 3H19Q21 3 21 5V8 M21 16V19Q21 21 19 21H16 M8 21H5Q3 21 3 19V16 M9 9V11 M15 9V11 M9 15Q12 18 15 15',
  center: 'M12 3V8 M12 16V21 M3 12H8 M16 12H21 M12 11.4A.6 .6 0 1 0 12.01 11.4Z',
  rings: 'M12 3A9 9 0 1 0 12 21A9 9 0 1 0 12 3 M12 7.5A4.5 4.5 0 1 0 12 16.5A4.5 4.5 0 1 0 12 7.5 M12 11.4A.6 .6 0 1 0 12.01 11.4Z',
  picture: 'M3 5H21V19H3Z M3 16 9 10 14 15 17 12 21 16',
  style: 'M12 3A9 9 0 1 0 12 21A9 9 0 1 0 12 3 M12 3V21 M12 7.5H19.7 M12 12H21 M12 16.5H19.7',
  chosen: 'M5 12.5 10 17.5 19 7',
  page: 'M5 3H19V21H5Z M8.5 8H15.5 M8.5 12H15.5 M8.5 16H13',
  filters: 'M4 5H20L14 12.5V19L10 17V12.5Z',
  layers: 'M12 4 21 9 12 14 3 9Z M3 14 12 19 21 14',
  history: 'M12 3A9 9 0 1 0 12 21A9 9 0 1 0 12 3 M12 7V12L15.5 14',
  bars: 'M6 20V10 M12 20V4 M18 20V13',
  detail: 'M12 3A9 9 0 1 0 12 21A9 9 0 1 0 12 3 M12 11V16.5 M12 7.4A.5 .5 0 1 0 12.01 7.4Z',
  replay: 'M4 10A8 8 0 1 1 5 17 M4 4V10H10 M11 9V15L15 12Z',
  undo: 'M4 5V10H9 M4.6 10A8 8 0 1 1 5 16',
  minus: 'M6 12H18',
  plus: 'M12 6V18 M6 12H18',
  expand: 'M8 3H3V8 M16 3H21V8 M3 16V21H8 M21 16V21H16 M12 8A4 4 0 1 0 12 16A4 4 0 1 0 12 8',
  collapse: 'M3 8H8V3 M16 3V8H21 M3 16H8V21 M21 16H16V21',
  tour: 'M12 2A10 10 0 1 0 12 22A10 10 0 1 0 12 2 M10 7.7V16.3L16.5 12Z',
  pause: 'M12 2A10 10 0 1 0 12 22A10 10 0 1 0 12 2 M9.5 8V16 M14.5 8V16',
  muted: 'M3 9H7L12 5V19L7 15H3Z M16 9L22 15 M16 15L22 9',
  sound: 'M3 9H7L12 5V19L7 15H3Z M15 8Q19 12 15 16 M18 5Q25 12 18 19',
};

const actions = {
  tour: ['Tour', 'tour', 'Stop tour', 'pause'],
  expand: ['Expand', 'expand', 'Close reading', 'collapse'],
  closeup: ['Close-up', 'lens', 'Back', 'overview'],
};
const lasting = ['tour', 'expand'];

function icon(key) {
  return '<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="' + icons[key] + '"/></svg>';
}

const line = hint => hint ? '<small>' + hint + '</small>' : '';

function button(id, glyph, caption, short = false) {
  return '<button data-ui="' + id + '" aria-label="' + caption + '" title="' + caption + '">' + icon(glyph)
    + (short ? '' : '<span data-caption>' + caption + '</span>') + '</button>';
}

function tile(id, glyph, caption, hint, attribute = 'ui') {
  return '<button data-' + attribute + '="' + id + '">' + icon(glyph) + '<span><b data-caption>' + caption + '</b>'
    + (attribute === 'open' ? '<em data-ui="' + id + 'Summary"></em>' : '') + '<small>' + hint + '</small></span></button>';
}

const way = (page, glyph, caption, hint) => tile(page, glyph, caption, hint, 'open');

function field(id, caption, options = [], hint = '') {
  return '<label class="hx-line hx-choice"><span><span data-caption>' + caption + '</span>' + line(hint) + '</span><b></b>' + icon('menu')
    + '<select data-ui="' + id + '" aria-label="' + caption + '">'
    + options.map(([v, word]) => '<option value="' + v + '">' + word + '</option>').join('') + '</select></label>';
}

function segments(id, caption, hint, options) {
  return '<div class="hx-group"><h3 id="hx-' + id + '">' + caption + line(hint) + '</h3><div class="hx-segments" role="radiogroup" aria-labelledby="hx-'
    + id + '" data-ui="' + id + '">' + options.map(([v, word], i) => '<label><input type="radio" name="hx-' + id + '" value="' + v + '"'
      + (i ? '' : ' checked') + '><span>' + word + '</span></label>').join('') + '</div></div>';
}

function rows(id, caption, options) {
  return '<div class="hx-lines" role="radiogroup" aria-label="' + caption + '" data-ui="' + id + '">'
    + options.map(([v, word, hint], i) => '<label class="hx-line hx-option"><span>' + word + line(hint) + '</span>' + icon('chosen')
      + '<input type="radio" name="hx-' + id + '" value="' + v + '"' + (i ? '' : ' checked') + '></label>').join('') + '</div>';
}

function check(id, caption, hint, on = false) {
  return '<label class="hx-line"><span>' + caption + line(hint) + '</span><input type="checkbox" role="switch" data-ui="'
    + id + '"' + (on ? ' checked' : '') + '></label>';
}

function slider(id, caption, hint, min, max, step = 1) {
  const act = (key, glyph, word) => '<button data-' + key + ' aria-label="' + word + ' ' + caption + '" title="' + word + '">' + icon(glyph) + '</button>';
  return '<div class="hx-slide"><label for="hx-' + id + '">' + caption + line(hint) + '</label>' + act('restore', 'undo', 'Reset')
    + act('step="-1"', 'minus', 'Decrease') + '<input type="range" id="hx-' + id + '" data-ui="' + id
    + '" min="' + min + '" max="' + max + '" step="' + step + '"><output for="hx-' + id + '"></output>' + act('step="1"', 'plus', 'Increase') + '</div>';
}

function section(caption, hint, body, attributes = '') {
  return '<section class="hx-section"' + attributes + '><h3>' + caption + line(hint) + '</h3>' + body + '</section>';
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
        ${button('exit', 'close', 'Exit')}
        ${button('sound', 'muted', 'Enable sound', true)}
        ${button('track', 'track', 'Track')}
        ${button('settingsOpen', 'settings', 'Settings')}
      </div>
      <div class="hx-notice" data-ui="notice" role="status"></div>
      <div class="hx-notice" data-ui="audioStatus" role="status" hidden></div>
      <div class="hx-depth" data-ui="depth" role="group" aria-label="Calibration rings" hidden>
        <div data-ui="depthMain">
          ${button('depthReturn', 'back', 'Back')}
          <p data-ui="depthHelp" role="status"></p>
          <input data-ui="depthSide" type="range" aria-label="Preview eye position" min="-70" max="70" value="0">
          <div class="hx-parallax" data-ui="depthTrace" aria-hidden="true" hidden><i data-ui="headDot"></i></div>
          ${button('depthTrack', 'track', 'Track')}
          ${button('depthMore', 'more', 'More')}
        </div>
        <div data-ui="depthTools" hidden>
          <button data-ui="depthRaise">Lift the rings again</button>
          <button data-ui="depthCenter">Recenter</button>
          <button data-ui="depthEye">Eyes: both</button>
          <button data-ui="depthMirror">Swap left and right</button>
          <button data-ui="depthGrid" value="lines">Grid: lines</button>
          <button data-ui="depthLess">Done</button>
        </div>
      </div>
      <div class="hx-empty" data-ui="empty" hidden></div>
      <div class="hx-dock">
        <div class="hx-charts">
          <button class="hx-chart" data-ui="chartOpen" aria-haspopup="dialog"><span data-ui="chartName"></span><small data-ui="chartCount"></small><small class="hx-warn" data-ui="stale"></small></button>
          ${button('before', 'back', 'Previous chart', true)}
          ${button('after', 'next', 'Next chart', true)}
        </div>
        <div class="hx-acts">
          ${button('closeup', 'lens', 'Close-up')}
          <button data-ui="leave" hidden>${icon('pause')}<span data-caption></span></button>
          ${button('moreOpen', 'more', 'More')}
        </div>
        <p class="sr" aria-live="polite"><span data-ui="spokenChart"></span> <span data-ui="spokenReading"></span></p>
        <button class="hx-reading" data-ui="readingOpen" aria-haspopup="dialog">
          <i data-ui="dot"></i><span><span data-ui="name"></span><small><span data-ui="origin"></span><span data-ui="state"></span></small></span><b data-ui="value"></b>${icon('menu')}
        </button>
        <div class="hx-heat" data-ui="heatBar" role="group" aria-label="Hourly view" hidden>
          ${field('heatView', 'View', [['day', 'Bars'], ['dial', 'Dial'], ['map', 'Week'], ['city', 'City']])}
          ${field('weekday', 'Day')}
          ${field('hour', 'Hour')}
          <button data-ui="peak">Peak</button>
        </div>
      </div>
    </div>
    <output class="hx-cadence" data-ui="cadence" hidden></output>
    <div class="hx-wake" data-ui="wake" aria-hidden="true" hidden></div>
    <div data-ui="curtain" class="hx-curtain" hidden></div>
    <section class="hx-sheet" data-ui="sheet" role="group" aria-labelledby="hx-heading" hidden>
      <div class="hx-sheet-top">${button('back', 'back', 'Back', true)}<div><h2 id="hx-heading" data-ui="heading" tabindex="-1"></h2><small data-ui="fresh" role="status"></small></div>${button('done', 'close', 'Done')}</div>
      <div data-page="readings">
        <div class="hx-segments hx-chips" data-ui="facets" role="group" hidden></div>
        <div class="hx-list" data-ui="list"></div>
        <div class="hx-about" data-ui="about"><p data-ui="note"></p><button data-open="detail">Details</button></div>
      </div>
      <div data-page="charts">
        <div class="hx-looks" data-ui="looks" hidden><h3 id="hx-looks">Scene for this chart</h3><div class="hx-segments" data-ui="look" role="group" aria-labelledby="hx-looks"></div></div>
        <div class="hx-list" data-ui="chartList"></div>
      </div>
      <div data-page="more">
        <div class="hx-tiles">
          ${tile('tour', 'tour', 'Tour', 'Shows one chart after another')}
          ${tile('replay', 'replay', 'Replay', 'Plays the opening again')}
          ${tile('expand', 'expand', 'Expand', 'Shows this reading big in front')}
          ${way('detail', 'detail', 'Details', 'All facts about this reading')}
          ${way('filters', 'filters', 'Filters', 'Range, provider and account')}
          ${way('style', 'style', 'Style', 'Four looks, and the grid')}
          ${tile('inspect', 'page', 'Full page', 'The normal AAC page')}
        </div>
      </div>
      <div data-page="style">
        ${rows('style', 'Style', [
          ['cinematic', 'Cinematic', 'Real light and real materials'],
          ['sculpted', 'Sculpted', 'A matte clay model, soft and calm'],
          ['mechanical', 'Mechanical', 'Steel and brass with sharp edges'],
          ['holographic', 'Holographic', 'Glowing blue lines made of light'],
        ])}
        ${segments('grid', 'Grid', 'Lines or dots that make depth easier to see', [['off', 'Off'], ['lines', 'Lines'], ['dots', 'Dots']])}
      </div>
      <div data-page="detail">
        <h3 data-ui="fullLabel"></h3>
        <strong data-ui="fullValue"></strong>
        <p data-ui="fullNote"></p>
        <p data-ui="exhibitNote"></p>
        <button data-ui="account">Account details</button>
      </div>
      <div data-page="filters">
        <div class="hx-lines">
          ${field('range', 'Range', [['24h','24 hours'],['7d','7 days'],['30d','30 days'],['90d','90 days'],['month','This month'],['all','All time'],['custom','Calendar…']], 'How far back the numbers go')}
          ${field('provider', 'Provider', [], 'Only the numbers of this provider')}
          ${field('measure', 'Measure', [['tokens','Tokens'],['cost','Cost']], 'What this chart counts')}
        </div>
        <div class="hx-tiles">
          ${tile('split', 'layers', 'Token types', 'Input, output and cache in their own colors')}
          ${tile('cache', 'replay', 'Cache reads', 'Adds repeated text the models read again')}
          ${tile('focus', 'history', 'Account history', 'Opens the past usage of this account')}
          ${tile('compare', 'bars', 'Compare', 'Adds the other accounts of this provider')}
        </div>
      </div>
      <div data-page="settings">
        <div class="hx-tiles">
          ${tile('depthCheck', 'rings', 'Calibration rings', '<span data-ui="ringsHint"></span>')}
          ${tile('center', 'center', 'Recenter', 'Where your head is now becomes the middle')}
        </div>
        ${segments('fx', 'Animation', 'Rain, boats and lights', [['live', 'Always'], ['intro', 'At the start'], ['off', 'Off']])}
        <div class="hx-tiles">
          ${way('audio', 'sound', 'Sound', 'Music, rain and touch sounds')}
          ${way('picture', 'picture', 'Picture', 'Brightness, sharpness and speed')}
          ${way('tuning', 'settings', 'Fine tuning', 'Only if the 3D effect looks crooked')}
        </div>
      </div>
      <div data-page="audio">
        <div class="hx-lines">
          ${check('music', 'Music', 'Plays softly under each scene')}
          ${check('ambience', 'Surroundings', 'Rain, waves, trains and wind')}
          ${check('sounds', 'Touch sounds', 'A short sound when you tap or swipe')}
        </div>
        <p data-ui="audioError" role="status" hidden></p>
      </div>
      <div data-page="picture">
        <div class="hx-lines">
          ${check('hdr', 'Bright lights', 'Lamps and lightning shine brighter than white (HDR)')}
          <div data-ui="hdrOptions" hidden>${slider('brilliance', 'How bright', '', 0, 100)}</div>
          <div data-ui="nativeOptions" hidden>${field('resolve', 'Sharpness', [['auto', 'Automatic'], ['adaptiveTemporal', 'Automatic, smoothed'], ['native', 'Full'], ['spatial', 'Saves power'], ['temporal', 'Saves power, smoothed']], 'How finely the scene is drawn')}</div>
          ${check('sustain', 'Full speed all the time', 'Off saves power when nothing moves', true)}
          ${check('diagnostics', 'Show frame rate', 'Pictures per second, in the corner')}
        </div>
        <p class="hx-fine"><span data-ui="hdrStatus" role="status">Standard range</span><span data-ui="nativeStatus" role="status"></span></p>
        <p class="hx-fine" data-ui="stats" hidden></p>
      </div>
      <div data-page="tuning">
        <div class="hx-tiles">${tile('reset', 'undo', 'Back to the recommended values', 'Resets the fold, the eyes, the camera and the screen')}</div>
        <div data-ui="foldOptions">
          ${segments('mode', 'Fold', 'Automatic bends the scene together with the phone', [['auto', 'Automatic'], ['duo', 'Folded'], ['flat', 'Flat']])}
          <p data-ui="hingeHint"></p>
        </div>
        <div class="hx-lines">${check('tabletop', 'Stand the scene on the glass', 'Off keeps it deeper behind the fold', true)}</div>
        ${section('Eyes', 'The scene is drawn for the spot where your eyes are', `
          <div data-ui="nativeLens">${segments('viewingEye', 'Look with', 'Auto uses the eye that is open', [['both', 'Both'], ['auto', 'Auto'], ['right', 'Right'], ['left', 'Left']])}</div>
          <div class="hx-lines">
            ${slider('eyeX', 'Sideways', 'Left or right of the middle', -70, 70)}
            ${slider('eyeY', 'Height', 'Above the lower half of the phone', 180, 380)}
            ${slider('eyeZ', 'Distance', 'From the phone to your eyes', 240, 490)}
          </div>`)}
        ${section('Camera', 'Only matters while Track is on', `
          <div class="hx-lines">
            <div data-folded>${field('camera', 'Camera is in the', [['top', 'Upper half'], ['floor', 'Lower half']], 'Change it if you hold the phone the other way round')}</div>
            ${check('mirror', 'Swap left and right', 'Turn it on if the scene follows you the wrong way')}
            <div data-tracked>${slider('cameraMm', 'Camera to fold', 'From the lens to the fold', 0, 130, 0.5)}</div>
            <div data-tracked>${slider('rangeScale', 'Strength', 'If the scene follows you too much or too little', 80, 120)}</div>
          </div>
          <details data-ui="windowCalibration" hidden><summary>Webcam on a flat screen</summary>
            <p>Measure the visible 3D area from left to right. Sit centered at your usual distance with the camera parallel to the screen. Enter both measurements to use this view with Track. Clear either for the flat preview.</p>
            <label class="hx-line"><span>View width</span><input class="field-input" type="number" inputmode="decimal" min="1" max="10000" step="any" data-ui="windowWidth"><b>mm</b></label>
            <label class="hx-line"><span>Eyes to screen</span><input class="field-input" type="number" inputmode="decimal" min="180" max="1500" step="any" data-ui="windowDistance"><b>mm</b></label>
            <p data-ui="windowStatus" role="status"></p>
          </details>`)}
        ${section('Hands', 'Control the scene without touching the phone', `
          <div class="hx-lines">${check('gestures', 'Hand gestures', 'Point, pinch and wave while Track is on')}</div>
          <p data-ui="handError" role="status" hidden></p>`, ' data-ui="handOptions" hidden')}
        ${section('Screen', 'The size of the display and its fold', `
          <p data-ui="measureHint"></p>
          <div class="hx-lines">
            ${slider('angle', 'Opening', 'How far the phone is open', 90, 150)}
            ${slider('hinge', 'Crease', 'Where the fold crosses the picture', 40, 60, 0.1)}
            ${slider('stripMm', 'Hidden strip', 'The gap in the picture along the fold', 0, 6, 0.1)}
            ${slider('widthMm', 'Width', 'Of the picture on the glass', 80, 190, 0.1)}
            ${slider('heightMm', 'Height', 'Both halves together', 95, 220, 0.1)}
            <div data-tracked>${slider('trim', 'Angle correction', 'Added to what the hinge reports', -6, 6, 0.1)}</div>
          </div>`, ' data-folded')}
        <details><summary>How it works</summary>
          <p>Stand the upper half upright with the fold running left to right. Center your face, then tap Track. Swipe up or down for charts, flick sideways to spin or spread two fingers to open a reading. Hold then drag to look around.</p>
          <div data-ui="handHelp" hidden><p>Point with your index finger, then curl and straighten it to select. Flick sideways to spin. Pinch and drag to turn or lift. Hold a still pinch to replay.</p>
          <p>Spread both hands to open a reading. Bring them together to close it. Sweep one open palm left or right to switch charts.</p>
          <p>Start with Both at your usual seated height. Depth looks strongest with one eye closed: Auto then draws for the one you keep open.</p></div>
          <p>The eye position is measured in millimeters from the middle of the crease. The strength corrects the measured distance from the lens to your eyes and with it all three directions.</p>
          <p data-ui="privacy"></p>
        </details>
      </div>
    </section>`;
  const ui = Object.fromEntries([...dialog.querySelectorAll('[data-ui]')].map(el => [el.dataset.ui, el]));
  ui.filtersOpen = dialog.querySelector('[data-open=filters]');
  const pages = Object.fromEntries([...dialog.querySelectorAll('[data-page]')].map(el => [el.dataset.page, el]));
  const refreshChoice = el => {
    el.parentElement.querySelector('b').textContent = el.selectedOptions[0]?.textContent || '–';
  };
  for (const el of dialog.querySelectorAll('[role=radiogroup]')) {
    Object.defineProperty(el, 'value', {
      get: () => el.querySelector('input:checked')?.value,
      set(value) { for (const option of el.querySelectorAll('input')) option.checked = option.value === value; },
    });
  }
  const choose = (el, value, options) => {
    if (options) {
      const current = el.options;
      if (current.length !== options.length || options.some(([v, text], i) => current[i].value !== v || current[i].textContent !== text)) {
        el.replaceChildren(...options.map(([v, text]) => new Option(text, v)));
      }
    }
    el.value = value;
    if (el.options) refreshChoice(el);
  };
  for (const el of dialog.querySelectorAll('select')) {
    refreshChoice(el);
    el.addEventListener('change', () => refreshChoice(el));
  }
  dialog.addEventListener('click', ({ target }) => {
    const act = target.closest('.hx-slide button');
    const input = act?.parentElement.querySelector('input');
    if (!input) return;
    if ('restore' in act.dataset) return input.restore();
    input[Number(act.dataset.step) > 0 ? 'stepUp' : 'stepDown']();
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  const relabel = (el, caption, glyph) => {
    if (el.title) {
      el.setAttribute('aria-label', caption);
      el.title = caption;
    }
    el.querySelector('path').setAttribute('d', icons[glyph]);
  };
  const word = (el, caption, hint) => {
    el.querySelector('[data-caption]').textContent = caption;
    if (hint) el.querySelector('small').textContent = hint;
  };
  let present = false;
  function arrange() {
    const running = lasting.find(name => dialog.dataset[name] === 'true');
    ui.closeup.hidden = !present || !!running;
    ui.leave.hidden = !running;
    if (!running) return;
    relabel(ui.leave, actions[running][2], actions[running][3]);
    word(ui.leave, actions[running][2]);
    ui.leave.onclick = () => ui[running].onclick();
  }
  function offer(reading) {
    present = reading;
    arrange();
  }
  function toggle(key, active) {
    const el = ui[key];
    if (key === 'sound') {
      el.setAttribute('aria-pressed', String(active));
      relabel(el, active ? 'Mute sound' : 'Enable sound', active ? 'sound' : 'muted');
      return;
    }
    if (el.getAttribute('aria-pressed') === String(active)) return;
    const [caption, glyph, ending, stop] = actions[key];
    el.setAttribute('aria-pressed', String(active));
    relabel(el, active ? ending : caption, active ? stop : glyph);
    word(el, active ? ending : caption);
    dialog.dataset[key] = String(active);
    arrange();
  }
  function amount(text = ui.value.textContent) {
    const { value, readingOpen } = ui;
    value.textContent = value.title = text;
    delete value.dataset.room;
    for (const room of ['row', 'lines']) {
      if ([value, readingOpen].every(el => el.scrollWidth <= el.clientWidth)) break;
      value.dataset.room = room;
    }
  }
  for (const key of Object.keys(actions)) toggle(key, false);
  keepKeyboard(dialog);
  return { dialog, ui, pages, choose, toggle, offer, amount, word };
}
