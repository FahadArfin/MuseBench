// Inert peer for the Windows process supervisor. No helper or remote endpoint is opened.
const assert = require('node:assert/strict');
const path = require('node:path');
const readline = require('node:readline');
const input = readline.createInterface({input:process.stdin});
const sessionId='saved-parent';
const session={sessionId,workspaceRoot:process.cwd(),status:'idle',activeTurnId:null,
  providerId:'meta',modelId:'fixture-model',approvalMode:{mode:'onRequest'},
  permissionState:{profileId:':ask-me',reviewerAuthority:'human',reviewerAttached:false,
    axes:{filesystem:'sandboxed',network:'restricted',approval:'onRequest',reviewer:'human'}}};
let steps=0;
input.on('line',line=>{
  const frame=JSON.parse(line);
  const reply=result=>console.log(JSON.stringify({jsonrpc:'2.0',id:frame.id,result}));
  switch (++steps) {
    case 1:
      assert.equal(frame.method,'initialize');
      return reply({experimentalApi:true,grantedCapabilities:['sessionMcp'],museHome:'fixture',
        platformFamily:'windows',platformOs:'windows',sandboxAvailability:'available',schema:{version:1,fingerprint:'FIXTURE_FINGERPRINT'},
        serverInfo:{name:'fixture',version:'1.4.14'},userAgent:'fixture'});
    case 2: return assert.deepEqual(frame,{jsonrpc:'2.0',method:'initialized'});
    case 3:
      assert.equal(frame.method,'permissionProfile/list');
      return reply({profiles:[{profileId:':ask-me',reviewerAuthority:'human',available:true}]});
    case 4:
      assert.equal(frame.method,'session/resume');
      assert.match(frame.params.commandId,/^[a-f\d]{8}-[a-f\d]{4}-7[a-f\d]{3}-[89ab][a-f\d]{3}-[a-f\d]{12}$/);
      assert.deepEqual(frame.params,{sessionId,excludeItems:false,history:'snapshot',commandId:frame.params.commandId,
        config:{mcpServers:{musebench_web:{command:path.join(process.cwd(),'MuseBenchPilot.exe'),args:['--native-public-web-stdio'],
          env:{},transport:'stdio',framing:'lineDelimitedJson',mode:'required'}}}});
      return reply({session,viewCursor:'fixture-1',pendingRequests:[],history:{mode:'snapshot',
        snapshot:{schemaVersion:1,viewCursor:'fixture-1',state:{activeTurn:null,items:[],queuedTurns:[]}}}});
    case 5:
      assert.deepEqual(frame,{jsonrpc:'2.0',id:4,method:'session/read',params:{sessionId}});
      return reply({session});
    case 6:
      assert.deepEqual(frame,{jsonrpc:'2.0',id:5,method:'mcpServer/list',params:{sessionId}});
      return reply({servers:[{name:'musebench_web',source:'session',transport:'stdio',oauth:'notSupported',privateCommand:'redacted'}]});
    default: throw Error('unexpected request');
  }
});
