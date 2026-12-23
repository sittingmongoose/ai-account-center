import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { askedBy } from '../asked.mjs';

const scenes = ['skyline', 'columns', 'ribbon', 'ring', 'stack', 'deck', 'beams', 'heat'];
const asked = askedBy('scenes', scenes, 'all');
const root = fileURLToPath(new URL('../../../../', import.meta.url));
const build = "import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/parallax.js'));";
let script;

async function open(t) {
  script ??= execFileSync('bun', ['-e', build], { cwd: root, maxBuffer: 24000000 });
  await t.page.route('**/parallax.js', route => route.fulfill({ body: script, contentType: 'text/javascript' }));
  await t.page.route('**/parallax.html', route => route.fulfill({ body: '<!doctype html><meta charset=utf-8><style>body{margin:0;background:#000}</style>', contentType: 'text/html' }));
  await t.goto('/parallax.html');
}

const fmt = v => v == null ? null : typeof v === 'number' ? Number(v.toFixed(3)) : v;
const compact = value => JSON.stringify(value, (_, v) => fmt(v));

const LIMITS = {
  rigidErrP90Px: 2.0,
  horizDriftP90Px: 1.5,
  returnMeanDiff: 0.75,
  returnChangedFrac: 0.01,
  minSweepVertDisparityPx: 4.0,
  minNearFarScaleDiff: 0.015,
  minDepthSpanMm: 35.0,
  minCloseupMarginFrac: 0.03,
  maxSkyErrPx: 18.0,
  minSkyRatio: 0.75,
  maxSkyRatio: 1.25,
  depthNoiseMm: 0.35,
};

const head = { sideways: 85, upright: 130, forward: 350 };
const macShare = 0.7;
const wallAnchors = new Set(['skyOffset', 'skyAxis', 'eye', 'horizonRays']);

function skyPass(pixels) {
  const exposure = Object.values(pixels.skyPixels);
  if (!pixels.skyExposed) return exposure.length > 0 && exposure.every(n => n === 0);
  if (pixels.stats.sky.textured > 0 && !pixels.skyResolvedCount) return false;
  const withinLimits = (count, error, ratio) => count > 0 && Number.isFinite(error) && Number.isFinite(ratio)
    && error <= LIMITS.maxSkyErrPx && ratio >= LIMITS.minSkyRatio && ratio <= LIMITS.maxSkyRatio;
  return withinLimits(pixels.skyCount, pixels.skyErrMedianPx, pixels.skyRatioMedian)
    && withinLimits(pixels.skyLayerCount, pixels.skyLayerErrMedianPx, pixels.skyLayerRatioMedian);
}


async function measureCase(t, mode, options = {}) {
  await open(t);
  const r = await t.page.evaluate(async config => (await import('/parallax.js')).witness(config), { mode, ...options });
  const p = r.result.pixels;
  console.log('DesktopWitness', mode, compact({
    trajectory: r.trajectory, pivots: r.result.pivotingNodes.length, nodes: r.result.glidingNodes.length,
    shaders: r.result.shaderGlides.length, sky: r.result.skyUniformDrift, rigid: p.rigidErrP90Px,
    horizontal: p.horizDriftP90Px, skyCount: p.skyCount, skyError: p.skyErrMedianPx, skyRatio: p.skyRatioMedian,
    vertical: p.sweepVertDisparityPx, scale: p.nearFarScaleDiff, span: p.depthRangeMm.spanMm,
    returnDiff: r.result.returnDiff, worstCloseup: r.result.worstCloseup,
  }));
  return r;
}

function independentFault(f) {
  const p = f.pixels;
  return {
    mesh: f.glidingNodes.length, vertex: f.shaderGlides.length, pivots: f.pivotingNodes.length,
    sky: f.skyUniformDrift, count: p.verticalCount, rigid: p.rigidErrP90Px, horizontal: p.horizDriftP90Px,
    skyCount: p.skyCount, skyError: p.skyErrMedianPx, skyRatio: p.skyRatioMedian,
    layerCount: p.skyLayerCount, layerError: p.skyLayerErrMedianPx, layerRatio: p.skyLayerRatioMedian,
  };
}

export const tests = {
  'Draw order controls visibility while geometry controls motion parallax': async t => {
    await open(t);
    const cases = await t.page.evaluate(async () => (await import('/parallax.js')).orderedSurface());
    console.log('OrderedSurface', compact(cases));
    for (const row of cases) {
      await t.check('A depth shift of ' + row.order + ' keeps occlusion, holes and physical depth',
        row.wrong === 0 && row.worstDraw < 1e-6 && row.worstGeometry < 1e-5, JSON.stringify(row));
    }
  },
  'Desktop calibrated primary depth resolves displaced geometry behind text and alpha cutouts': async t => {
    await open(t);
    const result = await t.page.evaluate(async () => (await import('/parallax.js')).depthWitness());
    console.log('DesktopDepth', JSON.stringify(result));
    for (const [name, sample] of Object.entries(result)) {
      await t.check('Primary depth and object ID match real pixels for ' + name,
        sample.dimensions[0] === 960 && sample.dimensions[1] === 624 && sample.wrongColor === 0
        && sample.wrongId === 0 && sample.wrongTag === 0 && sample.worstDepth < 1e-6, JSON.stringify(sample));
    }
    await t.check('Visible lettering preserves the displaced primary and moving it back restores the rear wall',
      result.displaced.hero > 0 && result.overlaid.ink > 0 && result.overlaid.hero === result.displaced.hero
      && result.letters.ink > 0 && result.letters.hero < result.displaced.hero && result.letters.hero > 0
      && result.flat.hero === 0 && result.restored.hero === 0, compact(result));
  },
  'Desktop calibrated matches distinguish camera drift, still pixels, repeated textures and wrong returns': async t => {
    await open(t);
    const r = await t.page.evaluate(async () => (await import('/parallax.js')).correspondenceWitness());
    console.log('DesktopCorrespondence', compact(r));
    const at = (m, dx) => m.dx !== null && Math.hypot(m.dx - dx, m.dy) < 0.1 && m.ncc >= 0.8;
    await t.check('Unique moving texture returns to its original pixel', at(r.valid, 13), compact(r.valid));
    await t.check('Stationary pixels are measured even away from predicted motion', at(r.still, 0) && at(r.farStill, 0), compact([r.still, r.farStill]));
    await t.check('Uniform camera error survives tracking as measured drift',
      at(r.drift, 19) && r.drift.dx - 13 > LIMITS.rigidErrP90Px, compact(r.drift));
    await t.check('An observed camera error survives verification from the middle of a sweep',
      at(r.driftSweep, 19) && r.driftSweep.dx - 13 > LIMITS.rigidErrP90Px, compact(r.driftSweep));
    await t.check('A pattern missing from the middle view cannot falsely confirm the endpoints',
      r.hiddenSweep.dx === null && r.hiddenSweep.stats.inconsistent > 0, compact(r.hiddenSweep));
    await t.check('Periodic peaks cannot certify a displacement',
      r.repeated.dx === null && r.repeated.stats.ambiguous > 0, compact(r.repeated));
    await t.check('A confident match that comes back to a different feature is rejected',
      r.reverse.dx === null && r.reverse.stats.inconsistent > 0, compact(r.reverse));
  },
};

for (const name of ['moving', 'fixed']) {
  tests['Desktop calibrated sky behind a stationary transparent foreground, ' + name] = async t => {
    const { result: { pixels: p } } = await measureCase(t, name === 'moving' ? 'valid' : 'skyOnly', { foreground: true });
    const evidence = compact({ sky: p.skyRatioMedian, layer: p.skyLayerRatioMedian, count: p.skyResolvedCount,
      error: p.skyErrMedianPx, foreground: p.skyOverlayCount, overlayRatio: p.skyOverlayRatioMedian, stats: p.stats.sky });
    console.log('ForegroundSky', name, evidence);
    await t.check('Visible sky is measured independently of foreground noise when ' + name,
      p.skyResolvedCount > 0 && p.skyOverlayCount > p.skyResolvedCount && Math.abs(p.skyOverlayRatioMedian) < .01,
      evidence);
    await t.check('The ' + name + ' sky behind the overlay is correctly classified',
      name === 'moving' ? skyPass(p) : !skyPass(p) && Math.abs(p.skyRatioMedian) < .01 && p.skyErrMedianPx > LIMITS.maxSkyErrPx,
      evidence);
  };
}

tests['Desktop calibrated window probe, normal close-up'] = async t => {
  const { result } = await measureCase(t, 'valid', { closeup: true });
  await t.check('Normal close-up stays in the frame and returns to its starting pose',
    result.worstCloseup.nearClipped === 0 && result.worstCloseup.worstMarginFrac >= LIMITS.minCloseupMarginFrac
    && result.returnDiff.maxMeanDiff < 0.5, compact(result.worstCloseup));
};

tests['Desktop calibrated independent motion, pivot, sky and display faults, meshGlide'] = async t => {
  const { result } = await measureCase(t, 'meshGlide');
  const fault = independentFault(result);
  await t.check('Moving only a mesh triggers tracking independently of uniforms',
    fault.vertex === 0 && fault.mesh > 0 && fault.rigid > LIMITS.rigidErrP90Px,
    compact(fault));
};

tests['Desktop calibrated independent motion, pivot, sky and display faults, pivotOnly'] = async t => {
  const { result } = await measureCase(t, 'pivotOnly');
  const fault = independentFault(result);
  await t.check('A pivoting card leaves the sky stable',
    fault.pivots > 0 && skyPass(result.pixels), compact(fault));
};

tests['Desktop calibrated independent motion, pivot, sky and display faults, skyOnly'] = async t => {
  const { result } = await measureCase(t, 'skyOnly');
  const fault = independentFault(result);
  await t.check('Sky drift alone fails with fixed world geometry',
    fault.pivots === 0 && fault.mesh === 0 && Object.keys(fault.sky).length === 0
    && fault.skyCount > 0 && fault.skyError > LIMITS.maxSkyErrPx
    && !skyPass(result.pixels) && fault.rigid <= LIMITS.rigidErrP90Px, compact(fault));
};

tests['Desktop calibrated sky hangs on the wall behind the last scenery'] = async t => {
  const wall = -260;
  const judge = async options => skyPass((await measureCase(t, options.mode ?? 'valid', options)).result.pixels);
  await t.check('A sky painted on the wall passes for that wall', await judge({ wall, judged: wall }));
  await t.check('A sky painted on the wall fails as a sky at infinity', !await judge({ wall }));
  await t.check('A sky at infinity fails for the wall', !await judge({ judged: wall }));
  await t.check('A sky that rides with the glass fails for the wall', !await judge({ mode: 'skyOnly', judged: wall }));
};

tests['Desktop calibrated independent motion, pivot, sky and display faults, cameraDrift'] = async t => {
  const { result } = await measureCase(t, 'cameraDrift');
  const fault = independentFault(result);
  await t.check('Camera-only horizontal drift is caught from the displayed image',
    fault.mesh === 0 && fault.vertex === 0 && fault.pivots === 0
    && fault.count >= 6 && fault.horizontal > LIMITS.horizDriftP90Px
    && fault.rigid > LIMITS.rigidErrP90Px, compact(fault));
};

tests['Desktop calibrated window probe, valid'] = async t => {
  const { result, trajectory } = await measureCase(t, 'valid');
  await t.check('Representative face-sample trajectory settles cleanly with no horizontal pull on vertical sweep',
    trajectory.allValid && trajectory.verticalLegXSpanMm < 0.25 && trajectory.verticalLegZSpanMm < LIMITS.depthNoiseMm
    && trajectory.verticalTravelMm > 60 && trajectory.nearFarSpanMm > 300 && trajectory.returnEyeErrMm < 0.05,
    compact(trajectory));
  await t.check('Valid rigid witness passes rigidity, pivot, return and depth disparity checks',
    result.glidingNodes.length === 0 && result.pivotingNodes.length === 0 && result.shaderGlides.length === 0
    && Object.keys(result.skyUniformDrift).length === 0
    && result.returnDiff.maxMeanDiff < LIMITS.returnMeanDiff
    && result.pixels.verticalCount >= 6 && result.pixels.rigidErrP90Px < LIMITS.rigidErrP90Px
    && result.pixels.horizDriftP90Px < LIMITS.horizDriftP90Px
    && skyPass(result.pixels) && result.pixels.skyResolvedCount > 0 && result.pixels.skyErrMedianPx <= LIMITS.maxSkyErrPx
    && result.pixels.skyRatioMedian >= LIMITS.minSkyRatio && result.pixels.skyRatioMedian <= LIMITS.maxSkyRatio
    && result.pixels.sweepVertDisparityPx > LIMITS.minSweepVertDisparityPx
    && result.pixels.nearFarScaleDiff > LIMITS.minNearFarScaleDiff
    && result.pixels.depthRangeMm.spanMm > LIMITS.minDepthSpanMm,
    compact(result));
  await t.check('Exposed sky cannot pass with missing tracks, while a fully occluded sky needs none',
    !skyPass({ ...result.pixels, skyCount: 0 }) && !skyPass({ ...result.pixels, skyLayerCount: 0 })
    && !skyPass({ ...result.pixels, skyResolvedCount: 0 })
    && skyPass({ skyExposed: false, skyPixels: { upperLeft: 0, lowerLeft: 0 } }), compact(result.pixels));
};

tests['Desktop calibrated window probe, gliding'] = async t => {
  const { result } = await measureCase(t, 'gliding');
  await t.check('Injected gliding mesh and vertex shader glide are caught in metrics and pixels',
    result.glidingNodes.length > 0 && result.shaderGlides.length > 0
    && result.pixels.rigidErrP90Px > LIMITS.rigidErrP90Px,
    compact({ nodes: result.glidingNodes, shaders: result.shaderGlides, rigidP90: result.pixels.rigidErrP90Px }));
};

tests['Desktop calibrated window probe, falsePivot'] = async t => {
  const { result } = await measureCase(t, 'falsePivot');
  await t.check('Injected eye-facing billboard and tilted sky are caught as false pivots',
    result.pivotingNodes.length > 0 && Object.keys(result.skyUniformDrift).length > 0
    && (result.pixels.skyErrMedianPx > LIMITS.maxSkyErrPx
      || result.pixels.skyRatioMedian < LIMITS.minSkyRatio
      || result.pixels.skyRatioMedian > LIMITS.maxSkyRatio),
    compact({ pivots: result.pivotingNodes, skyUniforms: result.skyUniformDrift, skyErr: result.pixels.skyErrMedianPx, skyRatio: result.pixels.skyRatioMedian }));
};

tests['Desktop calibrated window probe, vertexGlide'] = async t => {
  const { result } = await measureCase(t, 'vertexGlide');
  await t.check('Moving only shader vertices triggers the vertex probe with fixed object transforms',
    result.glidingNodes.length === 0 && result.shaderGlides.length > 0
    && result.pixels.rigidErrP90Px > LIMITS.rigidErrP90Px, compact(result));
};

tests['Desktop calibrated window probe, flatDepth'] = async t => {
  const { result } = await measureCase(t, 'flatDepth');
  await t.check('Collapsed flat depth is caught by depth span, sweep disparity and near/far expansion checks',
    result.pixels.verticalCount >= 6 && result.pixels.nearFarCount >= 6
    && result.pixels.depthRangeMm.spanMm < 1
    && Math.abs(result.pixels.sweepVertDisparityPx) < 1
    && Math.abs(result.pixels.nearFarScaleDiff) < 0.005,
    compact({ count: result.pixels.verticalCount, span: result.pixels.depthRangeMm.spanMm, vert: result.pixels.sweepVertDisparityPx, nf: result.pixels.nearFarScaleDiff }));
};

tests['Desktop calibrated window probe, clippedCloseup'] = async t => {
  const { result } = await measureCase(t, 'clippedCloseup', { closeup: true });
  await t.check('Clipped close-up witness is caught by close-up margin bounds',
    result.worstCloseup.worstMarginFrac < 0,
    compact(result.worstCloseup));
};

tests['Prairie furrows remain local across the hills during the sweep and approach'] = async t => {
  await open(t);
  const samples = await t.page.evaluate(async () => (await import('/parallax.js')).prairieFurrows());
  console.log('PrairieFurrows', compact(samples));
  for (const row of samples) {
    const plot = row.name + ' slope at ' + [row.left, row.back].join(', ');
    await t.check(plot + ' retains crop texture and resolved planting lines',
      row.contrast > 2 && (!row.inspect || row.repetition > .09), compact(row));
    await t.check(plot + ' avoids a repeating grid across the field',
      row.repetition < (row.inspect ? .3 : .16), compact(row));
  }
};

tests['Skyline crossing gallery retains interior contrast and wet roof detail'] = async t => {
  await open(t);
  const samples = await t.page.evaluate(async () => (await import('/parallax.js')).crossingGallery());
  console.log('Gallery', compact(samples));
  for (const row of samples) {
    await t.check(row.name + ' has light and occlusion inside the panes below the transom',
      row.panes.filter(range => range > 22).length >= 4, compact(row));
    await t.check(row.name + ' articulates the copper face away from its outline', row.copper > 22, compact(row));
    await t.check(row.name + ' resolves ribs and glass below the specular highlights',
      row.roof > 24 && row.roofMedian < 150, compact(row));
  }
};

tests['West Hall pavement receives the station shadow across the left sweep and approach'] = async t => {
  await open(t);
  const samples = await t.page.evaluate(async () => (await import('/parallax.js')).westHallPavement());
  console.log('WestHallPavement', JSON.stringify(samples));
  for (const row of samples) {
    const lines = Object.values(row.shade);
    await t.check(row.name + ' keeps the cast shadow on all the pavement it can see under the station',
      lines.every(line => line.darker >= .95 * line.exposed) && lines.reduce((sum, line) => sum + line.darker, 0) > 80, JSON.stringify(row));
    await t.check(row.name + ' keeps contact at the feet, open paving clear and the return exact',
      row.feet.darker > 8 && row.open.sampled > 40 && row.open.darker === 0 && row.restored === 0, JSON.stringify(row));
  }
  const facing = samples.filter(({ shade }) => shade.curb.darker > 40 && shade.paving.darker > 40);
  await t.check('The shaded curb and sidewalk show in every pose the platform does not hide them from',
    ['upperLeft', 'upperLeftReturn', 'near', 'far'].every(name => facing.some(row => row.name === name)), JSON.stringify(samples));
};

for (const tabletop of [false, true]) for (const kind of scenes) {
  for (const inspect of [false, true]) {
    const view = inspect ? 'closeup' : 'overview';
    const display = tabletop ? 'Laptop tabletop' : 'Desktop calibrated';
    tests[display + ' head-tracked optics in ' + kind + ' ' + view] = async t => {
      if (!await asked(t, kind)) return;
      await open(t);
      try {
        const share = tabletop || String(t.args.laptop) === '1' ? macShare : undefined;
        const r = await t.page.evaluate(async args => (await import('/parallax.js')).measureView(...args), [kind, inspect, share, tabletop]);
        if (share) {
          const path = r.trajectory;
          await t.check(kind + ' ' + view + ' uses the laptop profile and stays steady on straight reversals',
            path.allValid && path.verticalLegXSpanMm < .25 && path.verticalLegZSpanMm < LIMITS.depthNoiseMm
            && Math.abs(path.verticalTravelMm - head.upright * share) < .05
            && Math.abs(path.horizontalTravelMm - head.sideways * share) < .05
            && path.nearFarSpanMm > head.forward * 1.4 && path.returnEyeErrMm < .05, compact(path));
        }
        const v = r.view;
        console.log('DesktopOptics', compact({
          kind, view, share, tabletop, trajectory: r.trajectory, totalMs: r.totalMs, heapMB: r.heapMB,
          [view]: {
            hero: v.heroName,
            closeupOcclusion: v.closeupOcclusion,
            closeupVisibility: v.closeupVisibility,
            worstCloseup: v.worstCloseup,
            heroMargins: v.heroMargins,
            gliding: v.glidingNodes,
            pivoting: v.pivotingNodes,
            shaderGlides: v.shaderGlides,
            faceSelections: v.faceSelections,
            skyUniformDrift: v.skyUniformDrift,
            returnDiff: v.returnDiff,
            pixels: v.pixels,
          },
        }));
        await t.check(kind + ' ' + view + ' keeps world geometry and shader vertices rigid without gliding',
          v.glidingNodes.length === 0 && v.shaderGlides.length === 0 && v.returnDiff.maxMeanDiff <= LIMITS.returnMeanDiff,
          compact({ gliding: v.glidingNodes, shaders: v.shaderGlides, returnDiff: v.returnDiff }));
        await t.check(kind + ' ' + view + ' avoids false pivots in the scene and hangs its sky on the farthest edge of the last scenery',
          v.pivotingNodes.length === 0 && Object.keys(v.skyUniformDrift).every(name => wallAnchors.has(name)) && skyPass(v.pixels), compact({
            pivoting: v.pivotingNodes, skyUniforms: v.skyUniformDrift,
            skyCount: v.pixels.skyCount, skyLayerCount: v.pixels.skyLayerCount,
            skyErr: v.pixels.skyErrMedianPx, skyRatio: v.pixels.skyRatioMedian,
            skyPixels: v.pixels.skyPixels, skyResolvedCount: v.pixels.skyResolvedCount, stats: v.pixels.stats.sky,
          }));
        if (inspect) {
          await t.check(kind + ' preserves close-up hero margins without clipping across sweep and near/far leans',
            v.worstCloseup != null
            && v.worstCloseup.nearClipped === 0
            && v.worstCloseup.worstMarginFrac >= LIMITS.minCloseupMarginFrac
            && Object.keys(v.closeupVisibility).length === 5
            && (v.closeupOcclusion?.heroVisibleFrac ?? 0) >= 0.15,
            compact({ hero: v.heroName, occlusion: v.closeupOcclusion, worst: v.worstCloseup, margins: v.heroMargins }));
        } else {
          await t.check(kind + ' keeps geometry and primary pixels on the vertical epipolar line',
            v.pixels.verticalCount >= 6 && v.pixels.primaryCount >= 6
            && v.pixels.primaryRigidErrP90Px <= LIMITS.rigidErrP90Px && v.pixels.rigidErrP90Px <= LIMITS.rigidErrP90Px
            && v.pixels.horizDriftP90Px <= LIMITS.horizDriftP90Px && v.pixels.primaryHorizDriftP90Px <= LIMITS.horizDriftP90Px,
            compact({
              rigidP90: v.pixels.rigidErrP90Px, primaryP90: v.pixels.primaryRigidErrP90Px,
              horizP90: v.pixels.horizDriftP90Px, primaryHorizP90: v.pixels.primaryHorizDriftP90Px,
              counts: [v.pixels.verticalCount, v.pixels.primaryCount, v.pixels.overlayCount],
              worstPrimary: v.pixels.worstPrimary,
              worstPatches: v.pixels.worstPatches,
            }));
          await t.check(kind + ' shows real visible-pixel depth parallax across sweep and straight near/far',
            v.pixels.depthRangeMm.spanMm >= LIMITS.minDepthSpanMm
            && v.pixels.sweepVertDisparityPx != null && v.pixels.sweepVertDisparityPx >= LIMITS.minSweepVertDisparityPx
            && v.pixels.nearFarScaleDiff != null && v.pixels.nearFarScaleDiff >= LIMITS.minNearFarScaleDiff
            && v.pixels.nearFarPixelChange >= 0.05,
            compact({
              depthRangeMm: v.pixels.depthRangeMm,
              sweepVertDisparityPx: v.pixels.sweepVertDisparityPx,
              sweepVertExpectedPx: v.pixels.sweepVertExpectedPx,
              sweepHorizDisparityPx: v.pixels.sweepHorizDisparityPx,
              nearFarScaleNear: v.pixels.nearFarScaleNear,
              nearFarScaleFar: v.pixels.nearFarScaleFar,
              nearFarScaleDiff: v.pixels.nearFarScaleDiff,
              nearFarRadialDisparityPx: v.pixels.nearFarRadialDisparityPx,
              nearFarPixelChange: v.pixels.nearFarPixelChange,
            }));
        }
        const shots = String(t.args.shots ?? '');
        if (shots === '1' || shots === 'all' || shots.split(',').includes(kind)) {
          const poses = inspect ? [['neutral', 'neutral'], ['near', 'near']] : [['ul', 'upperLeft'], ['ll', 'lowerLeft']];
          for (const [suffix, pose] of poses) {
            await t.page.evaluate(async ([name, close]) => (await import('/parallax.js')).poseActiveScene(name, close), [pose, inspect]);
            await t.crop([tabletop ? 'tabletop-' + kind : kind, view, suffix].join('-'), t.page.locator('canvas'), kind + ' desktop calibrated window ' + view + ' ' + pose);
          }
        }
      } finally {
        await t.page.evaluate(async () => (await import('/parallax.js')).closeActiveScene()).catch(() => {});
      }
    };
  }
}

tests['Alpine ice veins taper across the exposed bank west of the chalet'] = async t => {
  await open(t);
  const samples = await t.page.evaluate(async () => (await import('/parallax.js')).chaletIce());
  console.log('ChaletIce', compact(samples));
  for (const row of samples) {
    await t.check(row.name + ' retains luminous ice against a dark bank',
      row.highlight > 20 && row.contrast > 21, compact(row));
    await t.check(row.name + ' separates bright veins instead of stacking them across most of the bank',
      row.repeated < .45, compact(row));
  }
};
