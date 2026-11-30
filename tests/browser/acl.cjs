const assert = require('node:assert/strict');

module.exports = async function aclTests(test) {
    await test('acl-provider', 'acl-provider', 1100, async (page) => {
        const stamp = Math.floor(Date.now() / 1000).toString(16);
        await page.route('**/access/ticket', (route) =>
            route.fulfill({
                json: {
                    data: {
                        username: 'user@pam',
                        ticket: `PBS:user@pam:${stamp}::test`,
                        CSRFPreventionToken: 'test',
                    },
                },
            }),
        );
        const reader = {
            path: '/object',
            ugid: 'user@pam',
            ugid_type: 'user',
            roleid: 'Reader',
            propagate: true,
        };
        let loads = 0;
        let late;
        await page.route('**/access/acl?all-for-authid=true', async (route) => {
            const request = ++loads;
            const stale = request === 2 || request === 4;
            if (stale)
                await new Promise((resolve) => {
                    late = resolve;
                });
            await route.fulfill({ json: { success: true, data: stale ? [] : [reader] } });
        });
        const login = page.getByRole('button', { name: 'Login' });
        const toggle = page.getByRole('button', { name: 'Switch provider' });
        const answer = (value) =>
            page.locator('#answer').getByText(value, { exact: true }).waitFor();
        await login.click();
        await answer('true');
        assert.equal(loads, 1);
        const stale = page.waitForRequest('**/access/acl?all-for-authid=true');
        await login.click();
        await stale;
        await toggle.click();
        await page.locator('#answer').waitFor({ state: 'detached' });
        late();
        await page.waitForFunction(
            () => document.querySelector('#events').innerText.trim().split('\n').length === 2,
        );
        const saved = await page.evaluate(() =>
            JSON.parse(localStorage.getItem('ProxmoxLocalAclTree')),
        );
        assert.deepEqual(saved.nodes, [reader]);
        await login.click();
        await page.waitForFunction(
            () => document.querySelector('#events').innerText.trim().split('\n').length === 3,
        );
        assert.equal(loads, 2, 'login without a mounted provider fetched the local tree');
        const reload = page.waitForResponse('**/access/acl?all-for-authid=true');
        await toggle.click();
        await reload;
        await answer('true');
        assert.equal(loads, 3, 'remount did not register a new loader');

        // The older of two refreshes for the same provider and user finishes last.
        const refresh = page.getByRole('button', { name: 'Refresh' });
        const first = page.waitForRequest('**/access/acl?all-for-authid=true');
        await refresh.click();
        await first;
        await refresh.click();
        const waitRefreshes = (n) =>
            page.waitForFunction(
                (n) =>
                    document
                        .querySelector('#events')
                        .innerText.split('\n')
                        .filter((line) => line === 'refresh').length === n,
                n,
            );
        await waitRefreshes(1);
        late();
        await waitRefreshes(2);
        await answer('true');
        assert.deepEqual(
            await page.evaluate(
                () => JSON.parse(localStorage.getItem('ProxmoxLocalAclTree')).nodes,
            ),
            [reader],
        );
    });
};
