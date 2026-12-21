import assert from 'node:assert/strict';
import {createInterface} from 'node:readline';
import {openControllerStorage} from '../../src/controller/storage-service.mjs';
import {createHistoryStore} from '../../src/controller/chat-history.mjs';
import {createOrdinaryCodeRequest} from '../../src/shared/native-ordinary-code-protocol.mjs';
import {createRetainedHistoryReader} from '../../src/shared/native-retained-code-reader.mjs';
import {projectCodeRead} from '../../src/compat/rust-code-projection.mjs';

const [mode,first,second,third] = process.argv.slice(2);
if (mode === 'seed') {
    const [dataDir,,taskId] = [first,second,third];
    const storage=openControllerStorage({dataDir}), db=storage.connection;
    try {
        const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
        const history=createHistoryStore(db);
        // A match at UTF-16 offset 301 makes the excerpt begin on a low surrogate.
        history.put(taskId,{id:'public-find-a',role:'user',text:'🌙'+'x'.repeat(299)+'Ξneedle end'});
        history.put(taskId,{id:'public-find-b',role:'assistant',text:'Second ΞNEEDLE 日本語'});
        const owner={projectId:task.projectId,taskId};
        const samples=[];
        function find(query,direction,cursor) {
            const params={...owner,query,direction,...(cursor?{cursor}:{})};
            const result=projectCodeRead('code.history.find',history.find(params));
            samples.push({params,result});
            return result.hit && {messageId:result.hit.messageId,offset:result.hit.offset};
        }
        let cursor=find('ξneedle','next');
        assert.equal(samples[0].result.hit.excerpt.charCodeAt(0),0xdf19);
        cursor=find('ξneedle','next',cursor);
        cursor=find('ξneedle','next',cursor);
        assert.equal(samples[2].result.wrapped,true);
        find('ξneedle','previous',cursor);
        find('not-in-this-chat','next');
        process.stdout.write(JSON.stringify(samples));
    } finally {await storage.close();}
} else {
    assert.equal(mode,'--wire');
    const generation=first, lines=createInterface({input:process.stdin,terminal:false});
    const input=lines[Symbol.asyncIterator]();
    async function exchange(wire) {
        process.stdout.write(JSON.stringify(wire)+'\n');
        const next=await input.next();
        assert.equal(next.done,false);
        return JSON.parse(next.value);
    }
    try {
        const data=JSON.parse((await input.next()).value);
        const reader=createRetainedHistoryReader({generation,exchange});
        const hello=await reader.hello();
        assert.deepEqual(hello.methods,['hello','code.history.find']);
        const owner=data[0].params;
        const denied=await exchange(createOrdinaryCodeRequest({generation,requestId:'mcp',method:'code.mcp.read',params:{taskId:owner.taskId,sessionId:third},expectedScope:'ordinary-code-v1'}));
        assert.equal(denied.error.code,'unavailable');
        await assert.rejects(reader.findChatHistory({...owner,taskId:'unowned'}),{code:'stale'});
        await assert.rejects(reader.findChatHistory({...owner,cursor:{messageId:'public-find-b',offset:7}}),{code:'stale'});
        for (const {params,result} of data) assert.deepEqual(await reader.findChatHistory(params),result);
        await assert.rejects(reader.findChatHistory({...data[1].params,query:'another-query'}),{code:'stale'});
    } finally {lines.close();process.stdin.unref();}
}
