import assert from 'node:assert/strict';

export async function seedAlternateSpace(spaces, current) {
    const space = await spaces.request({
        operation: 'create', serial: current.serial, name: 'Second workspace', displayName: 'Second owner',
    });
    const page = await spaces.request({
        operation: 'savePage', serial: space.serial, expectedRevision: null, pageId: null,
        title: 'Second private note', body: 'Only the second space',
    });
    return { view: page, alternate: page.activeId, alternatePage: page.page.id };
}

export async function readBackSwitchedSpace(spaces, initial) {
    const alternate = initial.spaces.find(row => row.name === 'Second workspace')?.id;
    const primary = initial.spaces.find(row => row.name === 'Source workspace')?.id;
    assert.equal(initial.spaces.length, 2);
    assert.ok(alternate && primary && primary !== alternate);
    assert.equal(initial.activeId, alternate);
    let view = await spaces.request({ operation: 'refresh', serial: initial.serial });
    assert.equal(view.snapshot.self.name, 'Second owner');
    assert.deepEqual(view.snapshot.pages.map(page => page.title), ['Second private note']);
    const alternatePage = view.snapshot.pages[0].id;
    view = await spaces.request({ operation: 'openPage', serial: view.serial, pageId: alternatePage });
    assert.equal(view.page.body, 'Only the second space');
    assert.deepEqual(view.history.map(row => row.revision), [1]);

    view = await spaces.request({ operation: 'select', serial: view.serial, id: primary });
    assert.equal(view.snapshot.self.name, 'Original owner');
    assert.deepEqual(view.snapshot.pages.map(page => page.title).sort(), ['Native note', 'Source note']);
    view = await spaces.request({ operation: 'select', serial: view.serial, id: alternate });
    assert.equal(view.activeId, alternate);
    assert.equal(view.snapshot.pages[0].id, alternatePage);
    return { primary, alternate, alternatePage };
}
