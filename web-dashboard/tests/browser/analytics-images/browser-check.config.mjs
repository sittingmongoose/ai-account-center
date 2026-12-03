import path from 'node:path';
import kit from '../browser-check.config.mjs';

export default (ctx) => {
	const kitDir = path.resolve(ctx.configDir, '..');
	return kit(new Proxy(ctx, { get: (target, key) => (key === 'configDir' ? kitDir : target[key]) }));
};
