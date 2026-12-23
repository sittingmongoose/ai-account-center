import Foundation
import JavaScriptCore

@main
struct TypographyChecks {
    static func main() {
        let context = JSContext()!
        let cache = MetalTypography.install(in: context)
        let result = context.evaluateScript(#"""
        (() => {
          const request = {
            width: 512, height: 144, color: 0xff2800ff, secondaryColor: 0x00ff80ff,
            size: .85, weight: 600, align: 'center', mono: false, shadow: false, readout: false, fit: false,
          };
          function check(condition, name) {
            if (!condition) throw new Error(name);
          }
          function render(text, options = {}) {
            const spec = {...request, lines: text.split('\n'), ...options};
            const {width, height} = spec;
            const data = __aacCaption(JSON.stringify(spec));
            check(data instanceof Uint8Array && data.length === width * height * 4, 'RGBA storage');
            let left = width, right = -1, bottom = height, top = -1;
            let ink = 0, dark = 0, edge = 0, above = 0, below = 0, primary = 0, secondary = 0;
            for (let i = 0; i < data.length; i += 4) {
              const x = i / 4 % width, y = Math.floor(i / 4 / width);
              const r = data[i], g = data[i+1], b = data[i+2], a = data[i+3];
              if (!a) continue;
              if (r < 20 && a >= 16) dark++;
              if (a > 64 && a < 180 && r >= 250 && Math.abs(g - 40) < 4 && b === 0) edge++;
              if (a < 200) continue;
              ink++;
              left = Math.min(left,x);
              right = Math.max(right,x);
              top = Math.max(top,y);
              bottom = Math.min(bottom,y);
              if (y >= height / 2) {
                above++;
                if (r === 255 && g === 40 && b === 0) primary++;
              } else {
                below++;
                if (r === 0 && g === 255 && b === 128) secondary++;
              }
            }
            return {data, ink, dark, edge, above, below, primary, secondary, left, right, top, bottom};
          }
          check(typeof document === 'undefined', 'isolated context');
          for (const bad of [null, {}, '{', ' '.repeat(16385), ...[
            {width: 2049}, {height: -1}, {height: 2049}, {width: 1e20}, {lines: []},
            {lines: Array(13).fill('a')}, {lines: ['a','b'], height: 1},
          ].map(change => JSON.stringify({...request, lines: ['a'], ...change}))]) {
            check(__aacCaption(bad) == null, 'bounded input');
          }
          const t = render('T');
          check(t.above > t.below * 1.4 && t.below > 100, 'bottom row first');
          check(t.edge > 20 && t.data[3] === 0 && t.data.at(-1) === 0, 'straight alpha on transparent ground');
          check(render('').data.every(v => v === 0), 'empty label');
          const plate = render('', {background: 0x2b1314e8}).data;
          check(plate[3] === 0 && plate[83] === 232 && Math.abs(plate[80] - 43) <= 1, 'rounded translucent plate');
          const pair = render('Été', {secondary: '42.8%', height: 288});
          check(pair.primary > 1000 && pair.secondary > 1000, 'primary and secondary color order');
          for (const text of ['Été', '京都', 'مرحبا', '🚀', 'e\u0301g']) {
            const row = render(text);
            check(row.ink > 200 && row.bottom > 0 && row.top < 143, 'Unicode bounds ' + text);
          }
          const lines = render('京都\n42%', {height: 288});
          check(lines.above > 1000 && lines.below > 1000, 'two lines');
          check(render('T', {align:'left'}).left < 6 && render('T', {align:'right'}).right > 505, 'alignment');
          check(render('88%', {weight:800}).ink > render('88%', {weight:300}).ink * 1.4, 'font weight');
          check(render('iiii', {mono:true}).right > render('iiii').right + 30, 'monospaced font');
          const shadow = render('T', {shadow:true});
          check(shadow.dark > 100 && render('T', {shadow:true, readout:true}).dark > shadow.dark, 'readout shadow');
          const lighthouse = {
            width:1080, size:.86, weight:690, fit:true, color:0xffebbeff,
            background:0x04111ee0, shadow:true, readout:true,
          };
          const alpine = {
            width:1032, height:288, size:.81, weight:700, fit:true, color:0xffffffff,
            background:0x030c19f0, secondary:'Décembre 12', secondaryColor:0x7be3faff, shadow:true,
          };
          const first = render('10 PM · 28.5%', lighthouse).data;
          const saved = first.slice();
          const changed = render('11 PM · 28.6%', lighthouse).data;
          check(changed.some((v,i) => v !== first[i]), 'new text with same style');
          const mountain = render('京都 · 42.8%', alpine).data;
          for (const [data,width,height,alpha] of [[first,1080,144,224],[mountain,1032,288,240]]) {
            check(data[3] === 0 && data.at(-1) === 0, 'transparent rounded corners');
            for (const y of [0,5,6,height-7,height-6,height-1]) {
              check(data[(y*width+12)*4+3] === alpha, 'continuous plate alpha');
            }
          }
          const light = {...alpine, background:0xfff8e8ff, color:0x212121ff};
          const plain = render('Peak · 42.8%', {...light, shadow:false}).data;
          const shaded = render('Peak · 42.8%', light).data;
          for (const offset of [0,1032*144*4]) {
            let halo = 0;
            for (let i=offset; i<offset+1032*144*4; i+=4) {
              if (plain[i] === 255 && shaded[i] < 250 && shaded[i] > 220) halo++;
            }
            check(halo > 100, 'soft shadows on both rows');
          }
          check(first.every((v,i) => v === saved[i]), 'earlier pixels survive subsequent draws');
          const again = render('10 PM · 28.5%', lighthouse).data;
          check(again.every((v,i) => v === saved[i]), 'style restored after two-line labels');
          const narrow = render('WWW', {width:64});
          const token = render('…', {width:64});
          check(narrow.ink > 0 && narrow.data.every((v,i) => v === token.data[i]), 'ellipsis');
          const value = render('1234567890.1234567890', {fit:true});
          check(value.left > 0 && value.right < 511 && value.top - value.bottom < 60, 'fit full measurement');
          return true;
        })()
        """#)
        guard result?.toBool() == true else { fatalError(context.exception?.toString() ?? "Caption checks failed") }
        checkSupersession()
        checkPreparation(context, cache)
        checkLifetime()
        print("Native caption pixel, bridge and preparation checks passed")
    }

    static func checkSupersession() {
        var demand = MetalTypography.Demand()
        let a = Data([1]), b = Data([2]), c = Data([3])
        precondition(demand.replace(with: [a, b]))
        let stale = demand.next()!
        precondition(stale.key == a && !demand.replace(with: [c, b]))
        demand.finish(stale, pixels: a)
        precondition(demand.take(a) == nil)
        let current = demand.next()!
        precondition(current.key == c)
        demand.finish(current, pixels: c)
        let limited = demand.next()!
        precondition(limited.key == b && limited.limit == current.limit - c.count)
        precondition(!demand.replace(with: [b]))
        demand.finish(limited, pixels: nil)
        let retry = demand.next()!
        precondition(retry.key == b && retry.limit == current.limit)
        demand.finish(retry, pixels: b)
        precondition(demand.next() == nil && demand.take(b) == b && demand.bytes == 0)
    }

    static func checkPreparation(_ context: JSContext, _ cache: MetalTypography.WarmCaptions) {
        func run(_ script: String) {
            guard context.evaluateScript(script)?.toBool() == true else {
                fatalError(context.exception?.toString() ?? "Caption preparation check failed")
            }
        }
        func expectBytes(_ count: Int) {
            cache.worker.sync {}
            precondition(cache.preparedBytes == count)
        }
        run(#"""
        function key(text, options = {}) {
          return JSON.stringify({
            width: 1080, height: 144, lines: [text], color: 0xffebbeff, secondaryColor: 0x7be3faff,
            background: 0x04111ee0, size: .86, weight: 690, align: 'center',
            mono: false, shadow: true, readout: true, fit: true, ...options,
          });
        }
        const keys = [
          key('10 PM · 28.5%'),
          key('京都 · 42.8%', {width:1032, height:288, secondary:'Décembre 12', readout:false}),
          key('مرحبا 🚀 e\u0301 · 1234567890.1234567890'.repeat(3), {width:512, background:null}),
          key('Été', {width:512, mono:true, shadow:false}),
          key('E\u0301te\u0301', {width:512, mono:true, shadow:false}),
        ];
        const warm = batch => __aacWarmCaptions(JSON.stringify(batch));
        const same = (a,b) => b instanceof Uint8Array && a.length === b.length && a.every((v,i) => v === b[i]);
        const cold = keys.map(k => __aacCaption(k));
        typeof __aacWarmCaptions === 'function'
        """#)
        let gate = DispatchSemaphore(value: 0)
        cache.worker.async { precondition(gate.wait(timeout: .now() + 10) == .success) }
        run(#"""
        const stale = key('superseded');
        warm([stale]);
        warm(keys);
        __aacPreparedCaption(keys[0]) == null && same(cold[0], __aacCaption(keys[0]))
        """#)
        precondition(cache.preparedBytes == 0)
        gate.signal()
        let total = (1080 + 1032 * 2 + 512 * 3) * 144 * 4
        expectBytes(total)
        let other = JSContext()!
        let separate = MetalTypography.install(in: other)
        let key = context.evaluateScript("keys[0]")!.toString()!
        let fallback = other.objectForKeyedSubscript("__aacCaption")!.call(withArguments: [key])
        precondition(fallback?.forProperty("length")?.toInt32() == 1080 * 144 * 4)
        precondition(separate.preparedBytes == 0 && cache.preparedBytes == total)
        run(#"""
        for (const bad of [undefined, null, {}, [], '{', 'null', '[1]', ' '.repeat(400000)]) {
          __aacWarmCaptions(bad);
        }
        same(cold[0], __aacPreparedCaption(keys[0])) && __aacPreparedCaption(keys[0]) == null
        """#)
        expectBytes(total - 1080 * 144 * 4)
        run("keys.slice(1).every((k,i) => same(cold[i+1], __aacCaption(k)))")
        expectBytes(0)
        run(#"""
        warm([keys[0], keys[0], key('x',{width:2049}), key('x',{lines:[]}), '{', keys[1]+' '.repeat(16385)]);
        true
        """#)
        expectBytes(1080 * 144 * 4)
        run("warm([keys[1]]); true")
        expectBytes(1032 * 288 * 4)
        run("warm([]); true")
        expectBytes(0)
        run(#"""
        const small = Array.from({length:13}, (_,i) => key(String(i), {width:64, height:16}));
        warm(small);
        true
        """#)
        expectBytes(12 * 64 * 16 * 4)
        run("__aacCaption(small[12]) instanceof Uint8Array")
        expectBytes(12 * 64 * 16 * 4)
        run("warm([key('', {width:2048, height:2048, background:null}), small[0]]); true")
        expectBytes(64 * 16 * 4)
        run("warm([]); warm([key('', {width:2048, height:2048, background:null}), small[0]]); true")
        expectBytes(16 * 1024 * 1024)
        run("warm([]); true")
        expectBytes(0)
    }

    static func checkLifetime() {
        weak var releasedContext: JSContext?
        weak var releasedCache: MetalTypography.WarmCaptions?
        let gate = DispatchSemaphore(value: 0)
        let worker = autoreleasepool {
            let context = JSContext()!
            let cache = MetalTypography.install(in: context)
            releasedContext = context
            releasedCache = cache
            cache.worker.async { precondition(gate.wait(timeout: .now() + 10) == .success) }
            context.evaluateScript(#"__aacWarmCaptions('["queued"]')"#)
            precondition(context.exception == nil)
            return cache.worker
        }
        precondition(releasedContext == nil && releasedCache == nil)
        gate.signal()
        worker.sync {}
    }
}
