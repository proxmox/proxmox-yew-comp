const assert = require('node:assert/strict');

module.exports = async function aclTests(test) {
    await test('acl-view', 'acl-view', 1100, async (page) => {
        const queries = [];
        let release;
        let releaseTwo;
        const holdTwo = new Promise((resolve) => {
            releaseTwo = resolve;
        });
        await page.route('**/access/acl?*', async (route) => {
            const params = new URL(route.request().url()).searchParams;
            const path = params.get('path');
            queries.push([path, params.get('exact')]);
            if (path === '/single')
                await new Promise((resolve) => {
                    release = resolve;
                });
            if (path === '/two') await holdTwo;
            const row = {
                path,
                ugid: 'user@pam',
                ugid_type: 'user',
                roleid: 'Reader',
                propagate: true,
            };
            // List the entries of '/one' out of order, including IDs that differ only in case.
            const oneRows = [row, { ...row, ugid: 'admin@pam' }, { ...row, ugid: 'User@pam' }];
            const rows = path === '/one' ? oneRows : [row];
            await route.fulfill({ json: { success: true, data: rows } });
        });
        const button = (name) => page.getByRole('button', { name, exact: true });
        const pending = page.waitForRequest('**/access/acl?path=*');
        await button('Single').click();
        const single = await pending;
        await button('Remove ACL Entry').waitFor();
        const one = page.waitForResponse('**/access/acl?path=%2Fone&exact=1');
        await button('Several').click();
        await one;
        assert.equal(await page.getByText('/one', { exact: true }).count(), 0);
        releaseTwo();
        const paths = page.locator('td').filter({ hasText: /^\/(one|two)$/ });
        await paths.first().waitFor();
        assert.deepEqual(await paths.allTextContents(), ['/two', '/one', '/one', '/one']);
        const users = page.locator('td').filter({ hasText: /@pam$/ });
        assert.deepEqual(await users.allTextContents(), [
            'user@pam',
            'admin@pam',
            'User@pam',
            'user@pam',
        ]);
        release();
        await single.response();
        assert.equal(await page.getByText('/single', { exact: true }).count(), 0);
        assert.equal(await button('Remove ACL Entry').count(), 0);
        const add = page.getByText('Add', { exact: true });
        assert.equal(await add.count(), 0);
        await button('Add only').click();
        await add.waitFor();
        assert.equal(await button('Remove ACL Entry').count(), 0);
        assert.deepEqual(queries.slice(0, 1), [['/single', null]]);
        assert.deepEqual(queries.slice(1).sort(), [
            ['/one', '1'],
            ['/two', '1'],
        ]);

        // Change just the interval; observe both a poll and its cancellation.
        const poll = () => page.waitForResponse('**/access/acl?path=%2Fone&exact=1');
        const started = poll();
        await button('Poll').click();
        await started;
        await poll();
        await button('Several').click();
        const stopped = queries.length;
        await page.waitForTimeout(300);
        assert.equal(queries.length, stopped);
        await button('Empty').click();
        assert.equal(await page.getByText('/one', { exact: true }).count(), 0);
    });
    await test('acl-picker', 'acl-picker', 1100, async (page) => {
        const field = page.locator('form input').first();
        const pickSource = (name) => page.getByRole('button', { name, exact: true }).click();
        const submitted = async (value) => {
            await pickSource('Submit');
            assert.equal(
                (await page.locator('#events').innerText()).trim().split('\n').at(-1),
                value,
            );
        };
        const url = '**/access/permissions';
        const sendPaths = (route) =>
            route.fulfill({ json: { success: true, data: { '/z': {}, '/a': {} } } });
        await page.route(url, sendPaths);
        assert.equal(await field.inputValue(), '/default');
        assert.equal(
            await page.evaluate(
                () =>
                    performance
                        .getEntriesByType('resource')
                        .filter((e) => e.name.endsWith('/access/permissions')).length,
            ),
            0,
        );
        await field.fill('/manual');
        const loaded = page.waitForResponse(url);
        await pickSource('Endpoint');
        await loaded;
        await submitted('/manual');
        await field.press('ArrowDown');
        const paths = page.locator('td').filter({ hasText: /^\/[az]$/ });
        await paths.first().waitFor();
        assert.deepEqual(await paths.allTextContents(), ['/a', '/z']);
        await page.getByText('/z', { exact: true }).click();
        await submitted('/z');
        await pickSource('Catalog');
        assert.equal(await field.inputValue(), '/z');
        await field.press('ArrowDown');
        const filter = page.getByLabel('Filter', { exact: true });
        await page.getByTitle('Site / East (/object/second)').waitFor();
        assert.equal(await page.getByText('Duplicate', { exact: true }).count(), 0);
        await filter.fill('EAST');
        await page.getByText('Site / East', { exact: true }).waitFor();
        assert.equal(await page.getByText('Site / West', { exact: true }).count(), 0);
        await filter.fill('FIRST');
        await page.getByText('Site / West', { exact: true }).click();
        await submitted('/object/first');
        // A held endpoint reply must not replace the catalog after a source switch.
        let release;
        await page.route(
            url,
            async (route) => {
                await new Promise((resolve) => {
                    release = resolve;
                });
                await sendPaths(route);
            },
            { times: 1 },
        );
        const pending = page.waitForRequest(url);
        await pickSource('Endpoint');
        const request = await pending;
        await pickSource('Catalog');
        release();
        await request.response(); // the fetch can also have been aborted
        await field.press('ArrowDown');
        await page.getByText('Site / East', { exact: true }).click();
        await submitted('/object/second');
        // A failed endpoint must not prevent manual entry.
        await page.route(url, (route) => route.fulfill({ status: 503, body: 'unavailable' }));
        const failed = page.waitForResponse(url);
        await pickSource('Endpoint');
        await failed;
        await field.fill('/not-listed');
        await submitted('/not-listed');
    });
    await test('acl-resolver', 'acl-resolver', 1100, async (page) => {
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
        await answer('false');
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
        assert.equal(loads, 2, 'login with a product resolver fetched the local tree');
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
