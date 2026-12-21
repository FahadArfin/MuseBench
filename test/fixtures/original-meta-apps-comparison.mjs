import assert from 'node:assert/strict';
import {chromium} from 'playwright';
import {readMetaApps} from '../../electron/meta-apps.mjs';
import {META_APPS} from '../../src/shared/meta-apps.mjs';
import {appsExpected,appsFixture} from '../../scripts/rust-migration/ordinary-meta-apps-fixture.mjs';
const browser=await chromium.launch({headless:true});
try{
    const page=await browser.newPage();let requests=0;
    await page.route('**/*',async route=>{
        if(route.request().url()!=='https://www.meta.ai/'){await route.abort();throw Error('Unexpected request');}
        requests++;await route.fulfill({contentType:'text/html',body:appsFixture});
    });
    await page.goto('https://www.meta.ai/');
    const scope={getURL:()=>page.url(),isDestroyed:()=>false,executeJavaScript:script=>page.evaluate(script)};
    const report=await readMetaApps(scope);assert.equal(report.status,'ready');
    assert.deepEqual(report.items,META_APPS.map((a,index)=>({id:a.id,status:appsExpected[index]})));
    assert.equal(requests,1);console.log(JSON.stringify({original:report,locallyFulfilledRequests:requests}));
}finally{await browser.close();}
