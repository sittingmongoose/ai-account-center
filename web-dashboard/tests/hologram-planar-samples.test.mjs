import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import { paneContactTaps } from '../hologram/pane-shadows.js';

const metal=name=>readFileSync(new URL('../../ios-app/AAC/Metal/Landscape'+name+'.swift',import.meta.url),'utf8');
const frame=metal('Frame'),encoder=metal('Encoder');
const begin=encoder.slice(encoder.indexOf('func begin('),encoder.indexOf('func encode('));
const water=encoder.slice(encoder.indexOf('if includesMirror {'),encoder.indexOf('} else if stormPass'));
const scene=encoder.slice(encoder.indexOf('if let timestamps'),encoder.indexOf('private mutating func storm'));
const storm=encoder.slice(encoder.indexOf('private mutating func storm'),encoder.indexOf('private func validate'));
const attachments=frame.slice(frame.indexOf('func pass(antialias'),frame.indexOf('struct LandscapeFences'));

test('Reflected geometry can use the renderer sample count on a memoryless auxiliary surface',()=>{
  const guard=frame.match(/if ([^\n]+) \{\s*descriptor.textureType = \.type2DMultisample/)[1];
  const available=Function('mirror','samples','return '+guard);
  for(const count of [1,2,4]){
    assert.equal(available(false,count),count>1);
    assert.equal(available(true,count),count>1,'reflection attachment missing for '+count+' samples');
  }
  assert.match(frame,/descriptor\.storageMode = \.memoryless\s*descriptor\.sampleCount = samples/);
  assert.match(frame,/if let z, let c = device\.makeTexture[\s\S]*?else \{ multisample = nil \}/);
});

test('The reflection uses its own available attachments before the first draw and respects the frame switch',()=>{
  assert.ok(/begin\(image, [^\n]+antialias: input.antialias\)/.test(water),'mirror is still single sample');
  assert.match(begin,/self\.antialias = antialias && surface\.multisample != nil\s*let pass = try surface\.pass\(antialias: self\.antialias, preserveDepth: preserveDepth\)/);
  assert.match(attachments,/let key = \(antialias \? 1 : 0\) \| \(preserveDepth \? 2 : 0\)/);
  assert.match(attachments,/if antialias, let samples = multisample \{/);
  assert.match(attachments,/pass\.colorAttachments\[0\]\.resolveTexture = color/);
  assert.match(attachments,/if preserveDepth \{\s*pass\.depthAttachment\.storeAction = \.multisampleResolve/);
  assert.match(encoder,/if antialias \{\s*guard let msaa = draw\.pipeline\.multisample/);
});

test('Water and storm targets request distinct sample counts even when dimensions match',()=>{
  assert.match(storm,/begin\(image, label: "Storm radiance"\)/);
  assert.match(frame,/let count = pass == \.storm \? 1 : samples/);
  assert.match(frame,/requestedSamples = samples/);
  assert.match(frame,/if let existing = mirror \? auxiliary : scene, existing\.width == width, existing\.height == height,\s*existing\.requestedSamples == count/);
  assert.match(storm,/slot\.target\([^\n]+pass: \.storm\)/);
  assert.match(water,/slot\.target\([^\n]+pass: \.reflection\)/);
});

test('Depth stays in tile memory unless a pass preserves it, and the stored depth is made once and resident only when used',()=>{
  const surface=frame.slice(frame.indexOf('final class LandscapeSurface'),frame.indexOf('struct LandscapeFences'));
  const target=frame.slice(frame.indexOf('func target('),frame.length);
  const renderer=metal('Renderer');
  assert.match(surface,/descriptor\.pixelFormat = \.depth32Float\s*descriptor\.usage = \.renderTarget\s*descriptor\.storageMode = \.memoryless\s*guard let depth = device\.makeTexture/);
  assert.match(surface,/func depth\(preserving: Bool\) throws -> any MTLTexture \{\s*guard preserving else \{ return transientDepth \}\s*if let storedDepth \{ return storedDepth \}/);
  assert.match(surface,/descriptor\.storageMode = \.private\s*descriptor\.usage = \[\.renderTarget, \.shaderRead\]\s*guard let stored = device\.makeTexture[^\n]+\s*stored\.label[^\n]+\s*storedDepth = stored/);
  assert.match(attachments,/let attached = try depth\(preserving: preserveDepth\)/);
  assert.equal(attachments.split('= attached').length,3);
  assert.match(target,/flight\.residency\.addAllocation\(surface\.color\)\s*if preserveDepth \{ flight\.residency\.addAllocation\(try surface\.depth\(preserving: true\)\) \}/);
  assert.doesNotMatch(frame,/LANDSCAPE_TRANSIENT|keepsDepth|keepDepth/);
  assert.equal(renderer.split('depth: surface.depth(preserving: preserveDepth)').length,3);
  assert.doesNotMatch(renderer,/depth: surface\.depth[,)]/);
});

test('Pass fences always exist and only the opted-in trial narrows queue transfer waits to the transfer window',()=>{
  const flights=readFileSync(new URL('../../ios-app/AAC/Metal/MetalFlights.swift',import.meta.url),'utf8');
  const maps=readFileSync(new URL('../../ios-app/AAC/Metal/MetalMaps.swift',import.meta.url),'utf8');
  const data=metal('Data');
  assert.match(frame,/let fences: LandscapeFences\n/);
  assert.match(frame,/guard let fences = LandscapeFences\(device: device\) else \{ throw LandscapeFailure\.command \}\s*self\.fences = fences/);
  assert.doesNotMatch(frame,/LANDSCAPE_PASS_FENCES/);
  assert.match(encoder,/private let passFences = LandscapeK5\.launch\.passFences/);
  assert.match(frame,/protocol LandscapeTarget:[^}]+\}[\s\S]*?func pass\(antialias: Bool, preserveDepth: Bool\) throws -> MTL4RenderPassDescriptor\n\}/);
  assert.match(begin,/var waits: MTLStages = nativeResolve \? \[\] : \.fragment\s*if !passFences \|\| flight\.awaitsTransfers \{ waits\.insert\(\.blit\) \}\s*if !waits\.isEmpty \{\s*encoder\.barrier\(afterQueueStages: waits, beforeStages: \[\.vertex, \.fragment\], visibilityOptions: \.device\)\s*\}/);
  assert.equal(encoder.split('afterQueueStages:').length,2);
  assert.match(flights,/var awaitsTransfers: Bool \{ transfers \|\| followsTransfers \}/);
  assert.match(flights,/let recording = slots\.contains \{ \$0\.recording != nil \}[\s\S]*followsTransfers: transferFlights > 0 \|\| recording\)/);
  assert.match(flights,/if flight\.transfers \{\s*transferFlights = Self\.capacity - 1\s*\} else if flight\.followsTransfers, transferFlights > 0 \{\s*transferFlights -= 1\s*\}/);
  const abort=flights.slice(flights.indexOf('func abort(_ flight: MetalFlight)'),flights.indexOf('func submit('));
  assert.doesNotMatch(abort,/transferFlights/);
  assert.match(data,/if try maps\.generate\(commandBuffer: flight\.commandBuffer, residency: flight\.residency, retain: flight\.keep\) \{\s*flight\.recordTransfers\(\)\s*\}/);
  assert.match(maps,/guard !pending\.isEmpty else \{ return false \}[\s\S]*pending\.removeAll\(keepingCapacity: true\)\s*return !items\.isEmpty/);
});

test('Scene depth preservation and the fragment dependency remain independent of water',()=>{
  assert.match(scene,/preserveDepth: preserveDepth/);
  assert.match(scene,/input\.antialias/);
  const post=encoder.slice(encoder.indexOf('private func endAuxiliary'),encoder.indexOf('private func validate'));
  assert.match(encoder,/nativeResolve = input\.resolve == \.native\s+dependencies = nativeResolve && passFences \? slot\.fences : nil/);
  assert.match(water,/try pass\(reflection,[^\n]+kind: 1\)\s+endAuxiliary\(reflection\)\s+planar = LandscapeTextureBinding\(texture: image\.color, sampler: mirrorSampler\)/);
  assert.match(post,/if let dependencies \{\s*encoder\.updateFence\(dependencies\.auxiliary, afterEncoderStages: \.fragment\)\s*\} else \{\s*encoder\.barrier\(afterStages: \.fragment, beforeQueueStages: \.fragment, visibilityOptions: \.device\)\s*\}/);
  assert.match(scene,/if let dependencies, includesLight \|\| includesMirror \|\| stormPass \{\s*encoder\.waitForFence\(dependencies\.auxiliary, beforeEncoderStages: \.fragment\)\s*\}\s*for region in input\.regions/);
  assert.match(storm,/endAuxiliary\(encoder\)\s+planar = LandscapeTextureBinding\(texture: image\.color, sampler: mirrorSampler\)/);
  assert.match(water,/planar = LandscapeTextureBinding\(texture: image\.color/);
  assert.doesNotMatch(water,/preserveDepth: true/);
  assert.doesNotMatch(storm,/antialias: true/);
});

test('Pane shadows land on the real receiver at its own depth, take the glass only from casters within the band, and darken each micro texel once after the level-0 gather',()=>{
  const taps=paneContactTaps.map(([x,y])=>`float2(${x.toFixed(1)}f, ${y.toFixed(1)}f)`).join(', ');
  const web=readFileSync(new URL('../hologram/optics.js',import.meta.url),'utf8');
  for(const copy of ['ios-app','PhoneKit']){
    const shader=readFileSync(new URL('../../'+copy+'/AAC/Metal/MetalFinish.metal',import.meta.url),'utf8');
    const finish=readFileSync(new URL('../../'+copy+'/AAC/Metal/MetalFinish.swift',import.meta.url),'utf8');
    const rule=shader.slice(shader.indexOf('struct FinishShadow'),shader.indexOf('constant float finishRestoreReach'));
    const kernel=rule.slice(rule.indexOf('kernel void finishPaneShadows'));
    const start=finish.indexOf('private func shade(');
    const shade=finish.slice(start,finish.indexOf('init(device:',start));
    assert.match(rule,/struct FinishShadow \{\s*float4x4 receiver;\s*float4 depths;\s*float4 contact;\s*\};/,copy+': the receiver words carry the contact shape');
    assert.match(finish,/static let paneShadeWords = 24\b/,copy+': 24 words per pane');
    assert.ok(rule.includes('constant float2 finishContactTaps[4] = { '+taps+' };'),copy+': the web contact taps');
    assert.equal(rule.match(/sample_compare\(/g)?.length,1,copy+': one compare site, in the tap loop');
    assert.doesNotMatch(rule,/min\(z, shade\.depths\.y\)/,copy+': no receiver is pulled onto the glass');
    assert.match(kernel,/float shadow = finishContact\(shadowMap, shade, float2\(pos\), float3\(z, [^;]+, shade\.contact\.y\);/,copy+': the surface takes casters within the fall');
    assert.match(kernel,/if \(z > shade\.depths\.y\) \{\s*shadow = max\(shadow, finishContact\(shadowMap, shade, float2\(pos\), float3\(shade\.depths\.y\), delta, shade\.depths\.x\)\);\s*\}/,copy+': the glass only behind it, only within the band, darkening once');
    assert.equal(kernel.match(/fine\.write\(/g)?.length,1,copy+': one write per micro texel');
    assert.match(kernel,/value\.a \*= half\(1\.0f - shade\.depths\.z \* shadow\);/,copy+': the web prefilter multiply, once');
    assert.equal(kernel.match(/value\.a \*=/g)?.length,1,copy+': one alpha multiply per micro texel');
    assert.equal(shade.match(/dispatchThreads\(/g)?.length,1,copy+': one dispatch per pane');
    assert.equal(finish.match(/try shade\(/g)?.length,1,copy+': one shade call site');
    assert.match(finish,/if level == 0, let paneShadow \{\s*try shade\(/,copy+': shaded once, right after the level-0 gather');
  }
  assert.match(web,/const vec2 contactTaps\[4\] = vec2\[4\]\(\$\{paneContactTaps\.map/,'the web prefilter uses the same taps');
  assert.match(web,/float shade = contact\(s, a, b, [^;]+, contactShape\.y\);\s*if \(dot\(plane\.xyz, surface\) \+ plane\.w < 0\.\) \{[^}]+glassFall\)\);\s*\}/,'the web prefilter makes the same two candidates');
  assert.doesNotMatch(web,/groundBand/,'the web band gate is gone');
});
