import assert from 'node:assert/strict';
import { createInterface } from 'node:readline';
import { openOrdinarySpaces } from '../../src/compat/ordinary-spaces-owner.mjs';
import { createSpacesProtection } from '../../src/compat/spaces-protection.mjs';

import { readBackSwitchedSpace, seedAlternateSpace } from './native-spaces-switch.mjs';

const [dataDir, mode] = process.argv.slice(2);
const input = createInterface({ input: process.stdin });
const answers = input[Symbol.asyncIterator]();
async function host(method, params = {}) {
    process.stdout.write(JSON.stringify({ method, params }) + '\n');
    const line = await answers.next();
    if (line.done) throw Error('Fixture host closed.');
    return JSON.parse(line.value);
}
const spaces = await openOrdinarySpaces({
    dataDir,
    assertCurrent: () => host('validate'),
    protection: createSpacesProtection({ request: host }),
    publishFile: params => host('publish', params),
});
try {
    let view = await spaces.request({ operation: 'list' });
    if (mode === 'seed') {
        assert.deepEqual(view.spaces, []);
        const second = await seedAlternateSpace(spaces, view);
        view = second.view;
        view = await spaces.request({ operation:'create', serial:view.serial, name:'Source workspace', displayName:'Original owner' });
        view = await spaces.request({ operation:'savePage', serial:view.serial, pageId:null, expectedRevision:null, title:'Source note', body:'Original body' });
        await host('result', { page:view.page.id, space:view.activeId, alternate:second.alternate, alternatePage:second.alternatePage });
    } else if (mode === 'readback-provision') {
        const first = view.spaces.find(row => row.name === 'First native space')?.id;
        const second = view.spaces.find(row => row.name === 'Recovered native space')?.id;
        assert.ok(first && second && first !== second);
        assert.equal(view.spaces.length,2);
        assert.equal(view.activeId,second);
        view=await spaces.request({operation:'refresh',serial:view.serial});
        assert.equal(view.snapshot.self.name,'Recovered member');
        assert.equal(view.snapshot.self.role,'owner');
        assert.deepEqual(view.snapshot.pages,[]);
        view=await spaces.request({operation:'select',serial:view.serial,id:first});
        assert.equal(view.snapshot.self.name,'First member');
        assert.equal(view.snapshot.self.role,'owner');
        assert.deepEqual(view.snapshot.pages.map(p=>p.title),['Native provision note']);
        const page=view.snapshot.pages[0].id;
        view=await spaces.request({operation:'openPage',serial:view.serial,pageId:page});
        assert.equal(view.page.body,'Retained across recovery');
        assert.deepEqual(view.history.map(r=>r.revision),[1]);
        await host('result',{first,second,page});
    } else if (mode === 'readback-switch') {
        await host('result', await readBackSwitchedSpace(spaces, view));
    } else {
        assert.equal(mode, 'readback');
        view = await spaces.request({ operation:'refresh', serial:view.serial });
        const notes = view.snapshot.pages;
        assert.equal(notes.length, 2);
        const original = notes.find(p => p.title === 'Source note');
        const created = notes.find(p => p.title === 'Native note');
        view = await spaces.request({ operation:'openPage', serial:view.serial, pageId:original.id });
        assert.equal(view.page.body, 'Original body');
        assert.deepEqual(view.history.map(r => r.revision), [3, 2, 1]);
        assert.equal(view.discussion.items.length, 1);
        assert.equal(view.discussion.items[0].text, 'Reviewed locally');
        assert.equal(view.discussion.items[0].resolved, true);
        view = await spaces.request({ operation:'openPage', serial:view.serial, pageId:created.id });
        assert.equal(view.page.body, 'Native body');
        await host('result', { original:original.id, created:created.id, space:view.activeId });
    }
} finally {
    await spaces.close();
    input.close();
}
