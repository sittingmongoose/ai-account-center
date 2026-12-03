import path from 'node:path';
import kit from '../browser-check.config.mjs';

export default (ctx) => {
	const kitDir = path.resolve(ctx.configDir, '..');
	const config = kit(new Proxy(ctx, { get: (target, key) => (key === 'configDir' ? kitDir : target[key]) }));
	config.consoleErrors = { ...config.consoleErrors, allow: [...config.consoleErrors.allow, /status of 401 .*\/api\//, /status of 429 .*\/api\/auth\/login/] };
	config.failedRequests = { ...config.failedRequests, allow: [...config.failedRequests.allow, /\/api\/auth\/login$/, /\/api\/status(\?|$)/] };
	const server = config.server;
	config.server = (c, s) => {
		const v = server(c, s);
		return { ...v, env: { ...v.env, CCS_DASHBOARD_AUTH_ENABLED: '1' } };
	};
	return config;
};
