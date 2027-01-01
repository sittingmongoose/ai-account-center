import { homeAccounts, homeProfiles } from '../home-fixture.mjs';

const soon = () => new Date(Date.now() + 2 * 86_400_000).toISOString();

function dashboardWith(rows) {
	const data = homeAccounts();
	const sampled = new Date(Date.now() - 120_000).toISOString();
	data.accounts.push({
		id: 'mistral:acct:51111111',
		provider: 'mistral',
		providerLabel: 'Mistral Vibe',
		label: 'Mistral Vibe',
		email: null,
		plan: 'Individual',
		platform: 'ubuntu',
		host: 'ubuntu',
		source: 'Mistral usage on Ubuntu',
		status: 'ok',
		message: null,
		fetchedAt: sampled,
		sampledAt: sampled,
		isActive: false,
		hidden: false,
		trayHidden: false,
		windows: rows,
		capabilities: {},
		signInNeeded: [],
	});
	return data;
}

export const tests = {
	async 'a Mistral row with a percentage and a reset but no amount shows its percentage and its reset'(t) {
		for (const f of [
			{ name: '1440', width: 1440, height: 900 },
			{ name: '390', width: 390, height: 844, mobile: true, safe: '0,0,34,0' },
		]) {
			await t.step(f.name, async () => {
				await t.newContext({
					viewport: { width: f.width, height: f.height },
					isMobile: !!f.mobile,
					hasTouch: !!f.mobile,
					deviceScaleFactor: 2,
					serviceWorkers: 'block',
				});
				await t.app.signIn();
				await t.app.stub(
					'/api/accounts/dashboard',
					dashboardWith([
						{
							key: 'vibe-monthly', label: 'Vibe monthly', kind: 'rate_limit',
							usedPercent: 6.25, remainingPercent: 93.75, resetAt: soon(), windowMinutes: null,
							used: 18.75, limit: 300, unit: 'USD',
						},
						{
							key: 'vibe-weekly', label: 'Vibe weekly', kind: 'rate_limit',
							usedPercent: 25, remainingPercent: 75, resetAt: soon(), windowMinutes: 10080,
							used: null, limit: null, unit: null,
						},
						{
							key: 'api-monthly', label: 'API monthly', kind: 'spend',
							usedPercent: 12.5, remainingPercent: 87.5, resetAt: soon(), windowMinutes: null,
							used: null, limit: null, unit: null,
						},
					]),
				);
				await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
				await t.goto(`/app/home${f.safe ? `?safe=${f.safe}` : ''}`, { settleMs: 300 });
				await t.until(
					'the Mistral card is drawn',
					() => [...document.querySelectorAll('.hcard')].some((c) => /Mistral Vibe/.test(c.textContent) && /Vibe weekly/.test(c.textContent)),
					null,
					{ timeout: 60000, hard: true },
				);
				const card = await t.page.evaluate(() => {
					const el = [...document.querySelectorAll('.hcard')].find((c) => /Mistral Vibe/.test(c.textContent));
					if (!el) return null;
					el.scrollIntoView({ block: 'center' });
					const text = (node) => node?.textContent?.trim() ?? '';
					return {
						meters: [...el.querySelectorAll('.hcard-meters .um')].map((m) => ({
							label: text(m.querySelector('.um-label')),
							num: text(m.querySelector('.um-num')),
							amt: text(m.querySelector('.um-amt')),
							reset: text(m.querySelector('.um-sub .um-full')) || text(m.querySelector('.um-sub')),
						})),
						amounts: [...el.querySelectorAll('.hamount')].map((a) => ({
							label: text(a.querySelector('dt span')),
							value: text(a.querySelector('dd b')),
							unit: text(a.querySelector('dd .hunit')),
							sub: text(a.querySelector('dd small')),
						})),
						sideways: document.documentElement.scrollWidth > innerWidth + 1,
					};
				});
				await t.equal(`${f.name}: today's row keeps its amount`, {
					label: card?.meters[0]?.label,
					num: card?.meters[0]?.num,
					amt: card?.meters[0]?.amt,
				}, { label: 'Vibe monthly', num: '6.25%', amt: '18.75 of 300 USD' });
				await t.check(`${f.name}: today's row carries its reset`, /^resets in /.test(card?.meters[0]?.reset ?? ''), card?.meters[0]?.reset ?? '');
				await t.check(`${f.name}: the same row without an amount says its percentage and its reset`, card?.meters[1]?.label === 'Vibe weekly'
					&& card?.meters[1]?.num === '25%'
					&& card?.meters[1]?.amt === ''
					&& /^resets in /.test(card?.meters[1]?.reset ?? ''), JSON.stringify(card?.meters[1]));
				await t.check(`${f.name}: the spend row without an amount says its percentage and its reset`, card?.amounts[0]?.label === 'API monthly'
					&& card?.amounts[0]?.value === '12.5% used'
					&& card?.amounts[0]?.unit === ''
					&& /^Resets /.test(card?.amounts[0]?.sub ?? ''), JSON.stringify(card?.amounts[0]));
				await t.check(`${f.name}: the card does not scroll sideways on a phone`, !card?.sideways, String(card?.sideways));
				await t.page.waitForTimeout(200);
				await t.snap(`mistral-row-without-an-amount-${f.name}`);
				await t.audit(`Mistral row without an amount ${f.name}`);
			});
		}
	},
};
