// Ordinary C0 contract only. Parser context is not native launch authority.
// No worker, controller, runtime factory, environment or provider is constructed.
import {CODE_METHODS,CODE_REGISTRY,validateCodeValue,codeError} from './native-code-protocol.mjs';
import {identifier,MAX_FRAME_BYTES} from './native-host-protocol.mjs';
export const ORDINARY_CODE_PROTOCOL=2,ORDINARY_CODE_SCOPE='ordinary-code-v1',ORDINARY_CODE_HELLO_CAPABILITY='code.ordinary.exec.v1';
export const ORDINARY_CODE_LIMITS=Object.freeze({frameBytes:MAX_FRAME_BYTES,pageBytes:512*1024,pageRecords:100,imageChunkBytes:64*1024,queueBytes:8*1024*1024,inFlight:32,contentEntries:2048,contentBytes:32*1024*1024,requestIds:100000});
const invalid=message=>{throw codeError('invalid',message);};
function freeze(value){if(value&&typeof value==='object'&&!Object.isFrozen(value)){for(const child of Object.values(value))freeze(child);Object.freeze(value);}return value;}
// Explicit reviewed coverage. New fixture methods never inherit an ordinary grant.
const METHOD_CATALOG=freeze([
 {
  "method": "hello",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "history.read",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "messageText.read",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "state.ack",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "shutdown",
  "slice": "C1a",
  "grant": "code.ordinary.cleanup.v1"
 },
 {
  "method": "code.snapshot",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.projects.page",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.tasks.page",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.task.read",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.project.create",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.project.open",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.project.select",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.task.select",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.task.create",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.task.rename",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.task.flags",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.task.delete",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.sidebar.move",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.instructions.set",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.memories.set",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.lesson.propose",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.lesson.decide",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.worktrees.read",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.worktree.create",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.worktree.open",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.worktree.recover",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.worktree.archive",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.worktree.restore",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.worktree.setup",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.history.find",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.chats.search",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.context.inspect",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.context.recent.prepare",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.context.recent.stage",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.context.recent.remove",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.context.recent.preference",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.draft.save",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.draft.transfer",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.prompts.read",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.prompts.park",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.prompts.restore",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.prompts.remove",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.image.import",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.image.read",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.import.prepare",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.import.read",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.import.search",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.import.confirm",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.import.discard",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.import.remove",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.review.diff",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.review.file",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.review.filePage",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.review.checkpoint",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.review.run",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.review.feedback",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.output.read",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.source.navigate",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.plan.update",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.plan.approve",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.review.mark",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.review.accept",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.checkpoint.restore",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.actions.read",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.actions.save",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.actions.run",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.validation.save",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.validation.run",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.check.run",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.check.cancel",
  "slice": "C1a",
  "grant": "code.ordinary.cleanup.v1"
 },
 {
  "method": "code.preview.start",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.preview.stop",
  "slice": "C1a",
  "grant": "code.ordinary.cleanup.v1"
 },
 {
  "method": "code.preview.inspect",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.runtime.connect",
  "slice": "C1a",
  "grant": "code.ordinary.exec.explicit.v1"
 },
 {
  "method": "code.runtime.disconnect",
  "slice": "C1a",
  "grant": "code.ordinary.cleanup.v1"
 },
 {
  "method": "code.runtime.access",
  "slice": "C1a",
  "grant": "code.ordinary.exec.explicit.v1"
 },
 {
  "method": "code.runtime.options",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.runtime.models",
  "slice": "C1a",
  "grant": "code.ordinary.exec.explicit.v1"
 },
 {
  "method": "code.message.send",
  "slice": "C1a",
  "grant": "code.ordinary.exec.explicit.v1"
 },
 {
  "method": "code.runtime.approval",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.runtime.input",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.queue.add",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.queue.move",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.queue.beginEdit",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.queue.edit",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.queue.send",
  "slice": "C1a",
  "grant": "code.ordinary.exec.explicit.v1"
 },
 {
  "method": "code.queue.steer",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.queue.remove",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.queue.pause",
  "slice": "C1a",
  "grant": "code.ordinary.cleanup.v1"
 },
 {
  "method": "code.queue.resume",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.queue.enabled",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.message.steer",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.chat.fork",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.chat.side",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.queue.side",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.workflow.save",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.workflow.delete",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.workflow.queue",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.context.handoff",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.goal.set",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.goal.continue",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.goal.pause",
  "slice": "C1a",
  "grant": "code.ordinary.cleanup.v1"
 },
 {
  "method": "code.reviewer.create",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.reviewer.integrate",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.reviewer.cancel",
  "slice": "C1a",
  "grant": "code.ordinary.cleanup.v1"
 },
 {
  "method": "code.child.inspect",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.child.send",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.child.followup",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.child.interrupt",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.child.stop",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.child.resume",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.child.reopen",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.child.close",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.child.readResult",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.child.retry",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.child.skip",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.session.compact",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.session.recover",
  "slice": "C1a",
  "grant": "code.ordinary.cleanup.v1"
 },
 {
  "method": "code.work.stop",
  "slice": "C1a",
  "grant": "code.ordinary.cleanup.v1"
 },
 {
  "method": "code.mcp.read",
  "slice": "later",
  "grant": null
 },
 {
  "method": "code.discovery.inspect",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.activity.read",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.activity.mark",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.refresh",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 },
 {
  "method": "code.error.clear",
  "slice": "C1a",
  "grant": "code.ordinary.local.v1"
 }
]);
export function assertOrdinaryCodeCoverage(methods){
 if(!Array.isArray(methods)||methods.length!==METHOD_CATALOG.length||new Set(methods).size!==methods.length||METHOD_CATALOG.some(row=>!methods.includes(row.method)))invalid('Ordinary catalog does not exactly cover the fixture methods.');
}
assertOrdinaryCodeCoverage(CODE_METHODS);
function narrow(schema){const result=structuredClone(schema);function visit(node){if(node.kind==='object'){delete node.fields.model;for(const child of Object.values(node.fields))visit(child);}if(node.item)visit(node.item);if(node.variants)node.variants.forEach(visit);}visit(result);return result;}
const registry=Object.create(null);
for(const row of METHOD_CATALOG){
 const base=CODE_REGISTRY[row.method],schema=narrow(base.schema);
 if(row.method==='hello')schema.fields.capabilities={kind:'array',item:{kind:'enum',values:[ORDINARY_CODE_HELLO_CAPABILITY]},min:1,max:1};
 if(row.method==='code.runtime.connect'){
  schema.fields.transport={kind:'enum',values:['exec']};
  schema.fields.workspaceTools={kind:'enum',values:[false],optional:true};
  delete schema.fields.workspaceToolset;delete schema.fields.toolDiscovery;
 }
 if(row.method==='code.project.create')schema.fields.template={kind:'enum',values:['tea-store'],optional:true};
 if(row.method==='code.task.create')schema.fields.mode={kind:'enum',values:['manual','muse']};
 if(row.method==='code.task.select'){schema.fields.searchProjectId={kind:'id',optional:true};schema.fields.searchArchived={kind:'boolean',optional:true};}
 // Explicit ordinary-only text update; omitted fields retain legacy full replacement.
 if(row.method==='code.draft.save'){schema.fields.textOnly={kind:'enum',values:[true],optional:true};schema.fields.previousMode={kind:'enum',values:['chat','plan'],optional:true};schema.fields.selection={kind:'string',min:1,max:4096,optional:true};}
 const unavailableReason=row.slice==='C1a'?null:row.slice==='C1b'?'This ordinary source read route has not been admitted.':'This operation is unavailable in ordinary exec-only Code.';
 const guard=row.method==='code.session.recover'?'exec-recovery-only':row.method==='code.chat.fork'?'exec-local-fork-only':null;
 registry[row.method]=freeze({kind:base.kind,targetMode:base.targetMode,scope:ORDINARY_CODE_SCOPE,grant:row.grant,slice:row.slice,guard,backend:row.slice==='C1a'?base.backend:null,projection:base.projection,evidence:base.evidence,unavailableReason,schema,validate(value){validateCodeValue(schema,value,'params');if(row.method!=='hello'){if(row.method==='code.project.create'){const {template,...baseParams}=value;base.validate(baseParams);}else if(row.method==='code.task.select'){const {searchProjectId,searchArchived,...baseParams}=value;if(searchArchived!==undefined&&searchProjectId===undefined)invalid('Archived search selection requires the original project.');base.validate(baseParams);}else if(row.method==='code.draft.save'){const {textOnly,selection,previousMode,...baseParams}=value;if(previousMode!==undefined&&(textOnly!==true||previousMode===value.mode))invalid('Invalid previous draft mode.');if((textOnly===true)!==(typeof selection==='string')||textOnly===true&&(value.files.length||value.images.length||value.annotations.length))invalid('Invalid text-only draft request.');base.validate(baseParams);}else base.validate(value);}return value;}});
}
export const ORDINARY_CODE_REGISTRY=Object.freeze(registry),ORDINARY_CODE_METHODS=Object.freeze(METHOD_CATALOG.map(row=>row.method));
export function ordinaryCodeMethodDefinition(method){if(!Object.hasOwn(registry,method))invalid('Method is not allowed in ordinary Code.');return registry[method];}
function context(generation,expectedScope){if(expectedScope!==ORDINARY_CODE_SCOPE)invalid('Parent-selected ordinary scope is required.');try{identifier(generation,'generation');}catch{invalid('Invalid generation.');}}
function envelope(value,generation,expectedScope,kind){
 context(generation,expectedScope);
 if(!value||typeof value!=='object'||Array.isArray(value)||Object.keys(value).some(key=>!['protocol','generation','kind','requestId','method',...(kind==='request'?['params']:['result','error'])].includes(key)))invalid('Unknown protocol field.');
 if(value.protocol!==2||value.generation!==generation||value.kind!==kind)invalid('Protocol or generation mismatch.');
 try{identifier(value.requestId,'request ID');}catch{invalid('Invalid request identity.');}
 if(Buffer.byteLength(JSON.stringify(value))>MAX_FRAME_BYTES)invalid('Frame exceeds 1 MiB.');
 return ordinaryCodeMethodDefinition(value.method);
}
export function validateOrdinaryCodeRequest(value,generation,expectedScope){const entry=envelope(value,generation,expectedScope,'request');entry.validate(value.params);return value;}
export function createOrdinaryCodeRequest(options){
 if(!options||Object.keys(options).some(key=>!['generation','requestId','method','params','expectedScope'].includes(key)))invalid('Unknown ordinary request builder field.');
 const {generation,requestId,method,params,expectedScope}=options;return validateOrdinaryCodeRequest({protocol:2,generation,kind:'request',requestId,method,params},generation,expectedScope);
}
export function ordinaryCodeUnavailableError(method){const entry=ordinaryCodeMethodDefinition(method);return{code:'unavailable',message:entry.unavailableReason??'Ordinary native execution has no verified owner binding.'};}
export function createOrdinaryUnavailableHello(generation){
 context(generation,ORDINARY_CODE_SCOPE);const availability=Object.fromEntries(ORDINARY_CODE_METHODS.map(method=>[method,{available:false,reason:ordinaryCodeUnavailableError(method).message}]));
 return{protocol:2,generation,methods:[],capabilities:{scope:ORDINARY_CODE_SCOPE,credentialMode:'cli-owned',transport:'exec',models:false,msp:false,appTools:false,publicWebMcp:false,externalRuntimeAdapter:{available:false,reason:'Ordinary native execution has no verified owner binding.'},methods:[],availability}};
}
// BEGIN GENERATED ORDINARY RESULT SCHEMAS
const RESULT_SCHEMAS=freeze({
 "types": {
  "CodeAvailability": {
   "kind": "object",
   "fields": {
    "available": {
     "kind": "boolean"
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeCapabilities": {
   "kind": "object",
   "fields": {
    "scope": {
     "kind": "ref",
     "name": "CodeScope",
     "args": []
    },
    "credentialMode": {
     "kind": "ref",
     "name": "CodeCredentialMode",
     "args": []
    },
    "transport": {
     "kind": "ref",
     "name": "CodeExecTransport",
     "args": []
    },
    "models": {
     "kind": "boolean"
    },
    "msp": {
     "kind": "boolean"
    },
    "appTools": {
     "kind": "boolean"
    },
    "publicWebMcp": {
     "kind": "boolean"
    },
    "externalRuntimeAdapter": {
     "kind": "ref",
     "name": "CodeAvailability",
     "args": []
    },
    "methods": {
     "kind": "array",
     "item": {
      "kind": "ref",
      "name": "CodeMethod",
      "args": []
     }
    },
    "availability": {
     "kind": "map",
     "key": {
      "kind": "ref",
      "name": "CodeMethod",
      "args": []
     },
     "value": {
      "kind": "ref",
      "name": "CodeAvailability",
      "args": []
     }
    }
   }
  },
  "CodeHello": {
   "kind": "object",
   "fields": {
    "protocol": {
     "kind": "integer",
     "min": 0
    },
    "generation": {
     "kind": "string"
    },
    "methods": {
     "kind": "array",
     "item": {
      "kind": "ref",
      "name": "CodeMethod",
      "args": []
     }
    },
    "capabilities": {
     "kind": "ref",
     "name": "CodeCapabilities",
     "args": []
    }
   }
  },
  "CodeScript": {
   "kind": "object",
   "fields": {
    "name": {
     "kind": "string"
    },
    "command": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    }
   }
  },
  "CodeLesson": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "title": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "applicability": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "status": {
     "kind": "string"
    },
    "sourceTaskId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "sourceMessageId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "createdAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "updatedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeProject": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "name": {
     "kind": "string"
    },
    "demo": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "branch": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "repositoryUrl": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "instructions": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "validationScripts": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeList",
      "args": [
       {
        "kind": "string"
       }
      ]
     }
    },
    "scripts": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeScript",
       "args": []
      }
     ]
    },
    "lessons": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeLesson",
       "args": []
      }
     ]
    }
   }
  },
  "CodeTask": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "projectId": {
     "kind": "string"
    },
    "title": {
     "kind": "string"
    },
    "mode": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "createdAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "updatedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "acceptedRevision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "pinned": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "archived": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "archivedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "runtimeBusy": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "runtimeStatus": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "runtimeComplete": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    }
   }
  },
  "CodeWorkflowPhase": {
   "kind": "object",
   "fields": {
    "title": {
     "kind": "string"
    },
    "instructions": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "budget": {
     "kind": "string"
    },
    "requiredChecks": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeList",
      "args": [
       {
        "kind": "string"
       }
      ]
     }
    }
   }
  },
  "CodeWorkflow": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "title": {
     "kind": "string"
    },
    "scope": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "string"
      }
     ]
    },
    "checks": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeText",
       "args": []
      }
     ]
    },
    "phases": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeWorkflowPhase",
       "args": []
      }
     ]
    }
   }
  },
  "CodeSnapshot": {
   "kind": "object",
   "fields": {
    "revision": {
     "kind": "revision"
    },
    "selection": {
     "kind": "string"
    },
    "active": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "Target",
      "args": []
     }
    },
    "projects": {
     "kind": "ref",
     "name": "CodePage",
     "args": [
      {
       "kind": "ref",
       "name": "CodeProject",
       "args": []
      }
     ]
    },
    "tasks": {
     "kind": "ref",
     "name": "CodePage",
     "args": [
      {
       "kind": "ref",
       "name": "CodeTask",
       "args": []
      }
     ]
    },
    "memories": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "workflows": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeWorkflow",
       "args": []
      }
     ]
    },
    "capabilities": {
     "kind": "ref",
     "name": "CodeCapabilities",
     "args": []
    },
    "sourceError": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeFileRef": {
   "kind": "object",
   "fields": {
    "path": {
     "kind": "string"
    },
    "hash": {
     "kind": "string"
    }
   }
  },
  "CodeImageBase": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "name": {
     "kind": "string"
    },
    "mime": {
     "kind": "string"
    },
    "bytes": {
     "kind": "integer",
     "min": 0
    }
   }
  },
  "CodePoint": {
   "kind": "object",
   "fields": {
    "x": {
     "kind": "number"
    },
    "y": {
     "kind": "number"
    }
   }
  },
  "CodeImageMark": {
   "kind": "object",
   "fields": {
    "kind": {
     "kind": "string"
    },
    "x": {
     "kind": "optional",
     "inner": {
      "kind": "number"
     }
    },
    "y": {
     "kind": "optional",
     "inner": {
      "kind": "number"
     }
    },
    "text": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "color": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "points": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeList",
      "args": [
       {
        "kind": "ref",
        "name": "CodePoint",
        "args": []
       }
      ]
     }
    }
   }
  },
  "CodeImageAnnotation": {
   "kind": "object",
   "fields": {
    "source": {
     "kind": "ref",
     "name": "CodeImageBase",
     "args": []
    },
    "marks": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeImageMark",
       "args": []
      }
     ]
    }
   }
  },
  "CodeImage": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "name": {
     "kind": "string"
    },
    "mime": {
     "kind": "string"
    },
    "bytes": {
     "kind": "integer",
     "min": 0
    },
    "annotation": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeImageAnnotation",
      "args": []
     }
    }
   }
  },
  "CodeStyles": {
   "kind": "object",
   "fields": {
    "color": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "backgroundColor": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "opacity": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "fontFamily": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "fontSize": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "fontWeight": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "lineHeight": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "letterSpacing": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "padding": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "margin": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "borderRadius": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "width": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "height": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeRect": {
   "kind": "object",
   "fields": {
    "x": {
     "kind": "number"
    },
    "y": {
     "kind": "number"
    },
    "width": {
     "kind": "number"
    },
    "height": {
     "kind": "number"
    }
   }
  },
  "CodeAnnotationTarget": {
   "kind": "object",
   "fields": {
    "selector": {
     "kind": "string"
    },
    "tag": {
     "kind": "string"
    },
    "title": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "rect": {
     "kind": "ref",
     "name": "CodeRect",
     "args": []
    },
    "styles": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeStyles",
      "args": []
     }
    }
   }
  },
  "CodeAnnotation": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "page": {
     "kind": "string"
    },
    "target": {
     "kind": "ref",
     "name": "CodeAnnotationTarget",
     "args": []
    },
    "note": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "styleChanges": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeStyles",
      "args": []
     }
    }
   }
  },
  "CodeDraft": {
   "kind": "object",
   "fields": {
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "mode": {
     "kind": "string"
    },
    "updatedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "files": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeFileRef",
       "args": []
      }
     ]
    },
    "images": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeImage",
       "args": []
      }
     ]
    },
    "annotations": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeList",
      "args": [
       {
        "kind": "ref",
        "name": "CodeAnnotation",
        "args": []
       }
      ]
     }
    }
   }
  },
  "CodePromptEntry": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "draft": {
     "kind": "ref",
     "name": "CodeDraft",
     "args": []
    }
   }
  },
  "CodeShelf": {
   "kind": "object",
   "fields": {
    "draft": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeDraft",
      "args": []
     }
    },
    "entries": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodePromptEntry",
       "args": []
      }
     ]
    },
    "draftRevision": {
     "kind": "revision"
    }
   }
  },
  "CodeRunOptions": {
   "kind": "object",
   "fields": {
    "budget": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "reasoning": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "approval": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeQueueWorkflow": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "title": {
     "kind": "string"
    },
    "phase": {
     "kind": "string"
    },
    "index": {
     "kind": "integer",
     "min": 0
    },
    "total": {
     "kind": "integer",
     "min": 0
    }
   }
  },
  "CodeQueueHandoff": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "sourceTaskId": {
     "kind": "string"
    },
    "sourceTitle": {
     "kind": "string"
    }
   }
  },
  "CodeQueueItem": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "revision": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "mode": {
     "kind": "string"
    },
    "files": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeFileRef",
       "args": []
      }
     ]
    },
    "images": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeImage",
       "args": []
      }
     ]
    },
    "annotations": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeAnnotation",
       "args": []
      }
     ]
    },
    "updatedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "at": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "delivery": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "requiredChecks": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeList",
      "args": [
       {
        "kind": "string"
       }
      ]
     }
    },
    "runOptions": {
     "kind": "ref",
     "name": "CodeQueueRunOptions",
     "args": []
    },
    "workflow": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeQueueWorkflow",
      "args": []
     }
    },
    "handoff": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeQueueHandoff",
      "args": []
     }
    }
   }
  },
  "CodeWork": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "taskId": {
     "kind": "string"
    },
    "projectId": {
     "kind": "string"
    },
    "title": {
     "kind": "string"
    },
    "projectName": {
     "kind": "string"
    },
    "label": {
     "kind": "string"
    },
    "kind": {
     "kind": "string"
    },
    "canStop": {
     "kind": "boolean"
    },
    "controlId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeActivity": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "taskId": {
     "kind": "string"
    },
    "source": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "sourceId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "kind": {
     "kind": "string"
    },
    "at": {
     "kind": "string"
    },
    "readAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "title": {
     "kind": "string"
    },
    "projectName": {
     "kind": "string"
    }
   }
  },
  "CodeSourceFile": {
   "kind": "object",
   "fields": {
    "path": {
     "kind": "string"
    },
    "status": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "additions": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "deletions": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "before": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "after": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "binary": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "approximate": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "omitted": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "beforeHash": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "afterHash": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "revision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "checkpointId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "restorable": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "stale": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "reviewed": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    }
   }
  },
  "CodeCheck": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "script": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "status": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    },
    "exitCode": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": -9007199254740991
     }
    },
    "log": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "startedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "endedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeCheckpointSummary": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "taskId": {
     "kind": "string"
    },
    "title": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    },
    "createdAt": {
     "kind": "string"
    }
   }
  },
  "CodeNativeSession": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "seeded": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "status": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "transport": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "fullAccess": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "workspaceTools": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "workspaceToolset": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeGoalDriver": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "armed": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "phase": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "rounds": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "maxRounds": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "deadline": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "minutes": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "repeatedFailures": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "lastFailure": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    }
   }
  },
  "CodeGoal": {
   "kind": "object",
   "fields": {
    "objective": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "status": {
     "kind": "string"
    },
    "driver": {
     "kind": "ref",
     "name": "CodeGoalDriver",
     "args": []
    }
   }
  },
  "CodeExecutionReceipt": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "phase": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "result": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "acceptance": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "delivery": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "createdAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "updatedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "runId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "nativeSessionId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "hostVersion": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "promptHash": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "revision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeSummarySection": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "projectId": {
     "kind": "string"
    },
    "title": {
     "kind": "string"
    },
    "mode": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "createdAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "updatedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "acceptedRevision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "pinned": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "archived": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "archivedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "runtimeBusy": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "runtimeStatus": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "runtimeComplete": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "request": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "plan": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "criteria": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeList",
      "args": [
       {
        "kind": "ref",
        "name": "CodeText",
        "args": []
       }
      ]
     }
    },
    "planApproved": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "revision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "baselineRevision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "previewRevision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "draft": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeDraft",
      "args": []
     }
    }
   }
  },
  "CodeQueueSection": {
   "kind": "object",
   "fields": {
    "queueEnabled": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "queuePaused": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "queueHold": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "queueError": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "items": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeQueueItem",
       "args": []
      }
     ]
    }
   }
  },
  "CodeActivitySection": {
   "kind": "object",
   "fields": {
    "items": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeWork",
       "args": []
      }
     ]
    },
    "events": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeActivity",
       "args": []
      }
     ]
    }
   }
  },
  "CodePreviewViewer": {
   "kind": "object",
   "fields": {
    "leaseId": {
     "kind": "string"
    },
    "url": {
     "kind": "string"
    }
   }
  },
  "CodePreviewStatus": {
   "kind": "object",
   "fields": {
    "status": {
     "kind": "ref",
     "name": "CodePreviewStatusKind",
     "args": []
    },
    "script": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "revision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "viewer": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodePreviewViewer",
      "args": []
     }
    }
   }
  },
  "CodeReviewSection": {
   "kind": "object",
   "fields": {
    "revision": {
     "kind": "string"
    },
    "planApproved": {
     "kind": "boolean"
    },
    "acceptedRevision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "previewRevision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "previewStatus": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodePreviewStatus",
      "args": []
     }
    },
    "changes": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeSourceFile",
       "args": []
      }
     ]
    },
    "check": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeCheck",
      "args": []
     }
    },
    "checks": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeCheck",
       "args": []
      }
     ]
    },
    "checkpoints": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeCheckpointSummary",
       "args": []
      }
     ]
    }
   }
  },
  "CodeCompactionReceipt": {
   "kind": "object",
   "fields": {
    "commandId": {
     "kind": "string"
    },
    "sessionId": {
     "kind": "string"
    },
    "turnId": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "at": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "itemId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "tokensBefore": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "tokensAfter": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "summarizedThrough": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeForkRelease": {
   "kind": "object",
   "fields": {
    "outcome": {
     "kind": "string"
    },
    "viewCursor": {
     "kind": "string"
    }
   }
  },
  "CodeForkReceipt": {
   "kind": "object",
   "fields": {
    "sessionId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "sourceSessionId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "commandId": {
     "kind": "string"
    },
    "lastTurnId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "childSessionId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "leaveCommandId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "status": {
     "kind": "string"
    },
    "at": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "release": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeForkRelease",
      "args": []
     }
    }
   }
  },
  "CodeInputPrompt": {
   "kind": "object",
   "fields": {
    "revision": {
     "kind": "integer",
     "min": 0
    }
   }
  },
  "CodeInputReceipt": {
   "kind": "object",
   "fields": {
    "commandId": {
     "kind": "string"
    },
    "sessionId": {
     "kind": "string"
    },
    "userInputId": {
     "kind": "string"
    },
    "turnId": {
     "kind": "string"
    },
    "operation": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "at": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "prompt": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeInputPrompt",
      "args": []
     }
    }
   }
  },
  "CodeSteeringReceipt": {
   "kind": "object",
   "fields": {
    "commandId": {
     "kind": "string"
    },
    "turnId": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "text": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "at": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeReviewContract": {
   "kind": "object",
   "fields": {
    "parentTaskId": {
     "kind": "string"
    },
    "parentProjectId": {
     "kind": "string"
    },
    "sourceRevision": {
     "kind": "string"
    },
    "inputRevision": {
     "kind": "string"
    },
    "role": {
     "kind": "string"
    },
    "question": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "budget": {
     "kind": "string"
    },
    "createdAt": {
     "kind": "string"
    },
    "integratedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeRecentContext": {
   "kind": "object",
   "fields": {
    "count": {
     "kind": "integer",
     "min": 0
    },
    "autoPrepare": {
     "kind": "boolean"
    },
    "prepared": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeRecentCapsule",
      "args": []
     }
    },
    "stagedDigest": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeSessionSection": {
   "kind": "object",
   "fields": {
    "nativeSession": {
     "kind": "ref",
     "name": "CodeNativeSession",
     "args": []
    },
    "goal": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeGoal",
      "args": []
     }
    },
    "recentContext": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeRecentContext",
      "args": []
     }
    },
    "forkReceipts": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeForkReceipt",
       "args": []
      }
     ]
    },
    "compactionReceipts": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeCompactionReceipt",
       "args": []
      }
     ]
    },
    "inputReceipts": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeInputReceipt",
       "args": []
      }
     ]
    },
    "steeringReceipts": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeSteeringReceipt",
       "args": []
      }
     ]
    },
    "reviewContract": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeReviewContract",
      "args": []
     }
    },
    "reviewChildren": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "string"
      }
     ]
    },
    "executionReceipts": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeExecutionReceipt",
       "args": []
      }
     ]
    },
    "runOptions": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeRunOptions",
      "args": []
     }
    }
   }
  },
  "CodeChildAttempt": {
   "kind": "object",
   "fields": {
    "childId": {
     "kind": "string"
    },
    "attempt": {
     "kind": "integer",
     "min": 0
    },
    "status": {
     "kind": "string"
    },
    "terminal": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "label": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "failureReason": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    }
   }
  },
  "CodeChildResult": {
   "kind": "object",
   "fields": {
    "summary": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "text": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "errorKind": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeChild": {
   "kind": "object",
   "fields": {
    "itemId": {
     "kind": "string"
    },
    "turnId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "kind": {
     "kind": "string"
    },
    "revision": {
     "kind": "integer",
     "min": 0
    },
    "status": {
     "kind": "string"
    },
    "controlStatus": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "objective": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "label": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "fallbackText": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "truncated": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "controlsUnavailable": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "childSessionId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "actions": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "string"
      }
     ]
    },
    "children": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeChildAttempt",
       "args": []
      }
     ]
    },
    "result": {
     "kind": "ref",
     "name": "CodeChildResult",
     "args": []
    }
   }
  },
  "CodeChildren": {
   "kind": "object",
   "fields": {
    "items": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeChild",
       "args": []
      }
     ]
    },
    "truncated": {
     "kind": "boolean"
    }
   }
  },
  "CodeApprovalChoice": {
   "kind": "object",
   "fields": {
    "label": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "description": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "choiceId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "scope": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "decision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "decisionToken": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeQuestionOption": {
   "kind": "object",
   "fields": {
    "label": {
     "kind": "string"
    },
    "description": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    }
   }
  },
  "CodeQuestionSelection": {
   "kind": "object",
   "fields": {
    "mode": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "minSelections": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "maxSelections": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    }
   }
  },
  "CodeQuestion": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "header": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "question": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "options": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeQuestionOption",
       "args": []
      }
     ]
    },
    "selection": {
     "kind": "ref",
     "name": "CodeQuestionSelection",
     "args": []
    }
   }
  },
  "CodePending": {
   "kind": "object",
   "fields": {
    "kind": {
     "kind": "string"
    },
    "sessionId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "approvalId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "userInputId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "turnId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "revision": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "title": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "description": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "availableChoices": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeApprovalChoice",
       "args": []
      }
     ]
    },
    "questions": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeQuestion",
       "args": []
      }
     ]
    }
   }
  },
  "CodeRuntimeSection": {
   "kind": "object",
   "fields": {
    "scope": {
     "kind": "ref",
     "name": "CodeScope",
     "args": []
    },
    "status": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "sdkVersion": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "hostVersion": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "sessionId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "nativeSessionId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "permissionVerified": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "cleanup": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "transport": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeExecTransport",
      "args": []
     }
    },
    "fullAccess": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "effectiveFullAccess": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "effectiveShellEnabled": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "shellEnabled": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "shellUnavailableReason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "turnId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "rootTurnId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "inputAccepted": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "runId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "planning": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "operationBusy": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "foregroundActive": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "childrenBusy": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "childWorkPending": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "sessionSeeded": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "durableSessions": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "imagesSupported": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "modelsSupported": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "hooksSupported": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "questionsSupported": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "steeringSupported": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "childControlsSupported": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "compactionSupported": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "interactiveAvailable": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "workspaceTools": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "liveVerified": {
     "kind": "boolean"
    },
    "runOptions": {
     "kind": "ref",
     "name": "CodeRunOptions",
     "args": []
    },
    "children": {
     "kind": "ref",
     "name": "CodeChildren",
     "args": []
    },
    "pending": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodePending",
      "args": []
     }
    }
   }
  },
  "CodeSectionPage": {
   "kind": "object",
   "fields": {
    "section": {
     "kind": "ref",
     "name": "CodeSection",
     "args": []
    },
    "target": {
     "kind": "ref",
     "name": "Target",
     "args": []
    },
    "revision": {
     "kind": "string"
    },
    "items": {
     "kind": "array",
     "item": {
      "kind": "ref",
      "name": "CodeData",
      "args": [
       {
        "kind": "ref",
        "name": "CodeSectionValue",
        "args": []
       }
      ]
     }
    },
    "nextCursor": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeWorktree": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "branch": {
     "kind": "string"
    },
    "base": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "commit": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "createdAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "status": {
     "kind": "string"
    },
    "available": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "locked": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "archiveCommit": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "archivedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "recoveredFrom": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeWorktrees": {
   "kind": "object",
   "fields": {
    "branch": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "head": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "dirty": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "items": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeWorktree",
       "args": []
      }
     ]
    }
   }
  },
  "CodeImportedSummary": {
   "kind": "object",
   "fields": {
    "format": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "sourceName": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "sourceDigest": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "importedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "messageCount": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "omittedMessages": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "omittedBlocks": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "simulation": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    }
   }
  },
  "CodeChatSearchRow": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "projectId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "title": {
     "kind": "string"
    },
    "mode": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "createdAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "updatedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "acceptedRevision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "pinned": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "archived": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "archivedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "runtimeBusy": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "runtimeStatus": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "runtimeComplete": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "projectName": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "snippet": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "messageId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "offset": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "at": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "imported": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeImportedSummary",
      "args": []
     }
    }
   }
  },
  "CodeHistoryHit": {
   "kind": "object",
   "fields": {
    "messageId": {
     "kind": "string"
    },
    "role": {
     "kind": "string"
    },
    "offset": {
     "kind": "integer",
     "min": 0
    },
    "length": {
     "kind": "integer",
     "min": 0
    },
    "excerptOffset": {
     "kind": "integer",
     "min": 0
    },
    "excerpt": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "captureTruncated": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    }
   }
  },
  "CodeHistoryFind": {
   "kind": "object",
   "fields": {
    "coverage": {
     "kind": "string"
    },
    "wrapped": {
     "kind": "boolean"
    },
    "hit": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeHistoryHit",
      "args": []
     }
    }
   }
  },
  "CodeContextAttachment": {
   "kind": "object",
   "fields": {
    "path": {
     "kind": "string"
    },
    "hash": {
     "kind": "string"
    },
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    }
   }
  },
  "CodeContextFile": {
   "kind": "object",
   "fields": {
    "path": {
     "kind": "string"
    },
    "hash": {
     "kind": "string"
    },
    "characters": {
     "kind": "integer",
     "min": 0
    }
   }
  },
  "CodeContext": {
   "kind": "object",
   "fields": {
    "characters": {
     "kind": "integer",
     "min": 0
    },
    "estimatedTokens": {
     "kind": "integer",
     "min": 0
    },
    "includedMessages": {
     "kind": "integer",
     "min": 0
    },
    "omittedMessages": {
     "kind": "integer",
     "min": 0
    },
    "truncatedMessages": {
     "kind": "integer",
     "min": 0
    },
    "fileCount": {
     "kind": "integer",
     "min": 0
    },
    "replayedFiles": {
     "kind": "integer",
     "min": 0
    },
    "limit": {
     "kind": "integer",
     "min": 0
    },
    "prompt": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "historyMode": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "attachments": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeContextAttachment",
       "args": []
      }
     ]
    },
    "files": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeContextFile",
       "args": []
      }
     ]
    }
   }
  },
  "CodeFileHistory": {
   "kind": "object",
   "fields": {
    "runId": {
     "kind": "string"
    },
    "capturedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodeFileReviewRow": {
   "kind": "object",
   "fields": {
    "path": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "beforeHash": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "afterHash": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "beforeSize": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "afterSize": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "binary": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "available": {
     "kind": "boolean"
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "countsKnown": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "additions": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "deletions": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "history": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeFileHistory",
       "args": []
      }
     ]
    }
   }
  },
  "CodeFileReview": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "scope": {
     "kind": "string"
    },
    "runId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "revision": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "capturedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "files": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeFileReviewRow",
       "args": []
      }
     ]
    }
   }
  },
  "CodeDiffLine": {
   "kind": "object",
   "fields": {
    "kind": {
     "kind": "string"
    },
    "oldLine": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "newLine": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "noNewline": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "continued": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "ending": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    }
   }
  },
  "CodeFilePage": {
   "kind": "object",
   "fields": {
    "path": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "nextCursor": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "totalRows": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "additions": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "deletions": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "approximate": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "rows": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeDiffLine",
       "args": []
      }
     ]
    }
   }
  },
  "CodeRestoreOperation": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "completed": {
     "kind": "integer",
     "min": 0
    },
    "total": {
     "kind": "integer",
     "min": 0
    },
    "pending": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeCheckpoint": {
   "kind": "object",
   "fields": {
    "revision": {
     "kind": "string"
    },
    "files": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeSourceFile",
       "args": []
      }
     ]
    },
    "operations": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeRestoreOperation",
       "args": []
      }
     ]
    }
   }
  },
  "CodeRunReview": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "runId": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "revision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "createdAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "capturedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "omittedFiles": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "sample": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "files": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeSourceFile",
       "args": []
      }
     ]
    }
   }
  },
  "CodeFeedback": {
   "kind": "object",
   "fields": {
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "revision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "taskId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "runId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "path": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeOutputSummary": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "label": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "received": {
     "kind": "integer",
     "min": 0
    },
    "length": {
     "kind": "integer",
     "min": 0
    },
    "captureTruncated": {
     "kind": "boolean"
    },
    "sourceTruncated": {
     "kind": "boolean"
    }
   }
  },
  "CodeOutputMatch": {
   "kind": "object",
   "fields": {
    "offset": {
     "kind": "integer",
     "min": 0
    },
    "length": {
     "kind": "integer",
     "min": 0
    }
   }
  },
  "CodeOutputSelection": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "label": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "received": {
     "kind": "integer",
     "min": 0
    },
    "length": {
     "kind": "integer",
     "min": 0
    },
    "captureTruncated": {
     "kind": "boolean"
    },
    "sourceTruncated": {
     "kind": "boolean"
    },
    "offset": {
     "kind": "integer",
     "min": 0
    },
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "match": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeOutputMatch",
      "args": []
     }
    }
   }
  },
  "CodeOutput": {
   "kind": "object",
   "fields": {
    "items": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeOutputSummary",
       "args": []
      }
     ]
    },
    "selected": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeOutputSelection",
      "args": []
     }
    }
   }
  },
  "CodeActionCommands": {
   "kind": "object",
   "fields": {
    "win32": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "darwin": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "linux": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeAction": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "name": {
     "kind": "string"
    },
    "cwd": {
     "kind": "string"
    },
    "timeoutSeconds": {
     "kind": "integer",
     "min": 0
    },
    "command": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "shell": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "supported": {
     "kind": "boolean"
    },
    "commands": {
     "kind": "ref",
     "name": "CodeActionCommands",
     "args": []
    }
   }
  },
  "CodeActions": {
   "kind": "object",
   "fields": {
    "projectId": {
     "kind": "string"
    },
    "taskId": {
     "kind": "string"
    },
    "platform": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    },
    "sample": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "actions": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeAction",
       "args": []
      }
     ]
    }
   }
  },
  "CodeMcpServer": {
   "kind": "object",
   "fields": {
    "name": {
     "kind": "string"
    },
    "source": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "transport": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "oauth": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    }
   }
  },
  "CodeMcp": {
   "kind": "object",
   "fields": {
    "sessionId": {
     "kind": "string"
    },
    "readAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "omitted": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "simulation": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "servers": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeMcpServer",
       "args": []
      }
     ]
    }
   }
  },
  "CodeSourceAuth": {
   "kind": "object",
   "fields": {
    "status": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeDiscoverySource": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "name": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    },
    "transport": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "headerKeys": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeList",
      "args": [
       {
        "kind": "string"
       }
      ]
     }
    },
    "environmentKeys": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeList",
      "args": [
       {
        "kind": "string"
       }
      ]
     }
    },
    "eligible": {
     "kind": "boolean"
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "authEligible": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "authBindingRevision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "auth": {
     "kind": "ref",
     "name": "CodeSourceAuth",
     "args": []
    }
   }
  },
  "CodeDiscovery": {
   "kind": "object",
   "fields": {
    "ownerId": {
     "kind": "string"
    },
    "rows": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeDiscoverySource",
       "args": []
      }
     ]
    }
   }
  },
  "CodeImportConversation": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "title": {
     "kind": "string"
    },
    "format": {
     "kind": "string"
    },
    "messageCount": {
     "kind": "integer",
     "min": 0
    },
    "textBytes": {
     "kind": "integer",
     "min": 0
    },
    "indexTerms": {
     "kind": "integer",
     "min": 0
    },
    "omittedMessages": {
     "kind": "integer",
     "min": 0
    },
    "omittedBlocks": {
     "kind": "integer",
     "min": 0
    },
    "snippet": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "duplicate": {
     "kind": "boolean"
    }
   }
  },
  "CodeImportPreview": {
   "kind": "object",
   "fields": {
    "token": {
     "kind": "string"
    },
    "sourceName": {
     "kind": "string"
    },
    "sourceDigest": {
     "kind": "string"
    },
    "expiresAt": {
     "kind": "string"
    },
    "skippedConversations": {
     "kind": "integer",
     "min": 0
    },
    "textBytes": {
     "kind": "integer",
     "min": 0
    },
    "simulation": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "conversations": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeImportConversation",
       "args": []
      }
     ]
    }
   }
  },
  "CodeImportConfirmation": {
   "kind": "object",
   "fields": {
    "imported": {
     "kind": "integer",
     "min": 0
    },
    "skipped": {
     "kind": "integer",
     "min": 0
    },
    "ids": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "string"
      }
     ]
    },
    "preview": {
     "kind": "ref",
     "name": "CodeImportPreview",
     "args": []
    }
   }
  },
  "CodeImportMessage": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "role": {
     "kind": "string"
    },
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "at": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "textLength": {
     "kind": "integer",
     "min": 0
    },
    "offset": {
     "kind": "integer",
     "min": 0
    },
    "captureTruncated": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "files": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeFileRef",
       "args": []
      }
     ]
    },
    "images": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeImage",
       "args": []
      }
     ]
    }
   }
  },
  "CodeImportRead": {
   "kind": "object",
   "fields": {
    "total": {
     "kind": "integer",
     "min": 0
    },
    "before": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "coverage": {
     "kind": "string"
    },
    "messages": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeImportMessage",
       "args": []
      }
     ]
    }
   }
  },
  "CodeImageChunk": {
   "kind": "object",
   "fields": {
    "kind": {
     "kind": "ref",
     "name": "CodeImageChunkKind",
     "args": []
    },
    "imageId": {
     "kind": "string"
    },
    "hash": {
     "kind": "string"
    },
    "mime": {
     "kind": "string"
    },
    "offset": {
     "kind": "integer",
     "min": 0
    },
    "totalBytes": {
     "kind": "integer",
     "min": 0
    },
    "base64": {
     "kind": "string"
    },
    "nextCursor": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeContentChunk": {
   "kind": "object",
   "fields": {
    "kind": {
     "kind": "ref",
     "name": "CodeContentChunkKind",
     "args": []
    },
    "bodyRef": {
     "kind": "string"
    },
    "encoding": {
     "kind": "ref",
     "name": "ContentEncoding",
     "args": []
    },
    "hash": {
     "kind": "string"
    },
    "offset": {
     "kind": "integer",
     "min": 0
    },
    "totalCharacters": {
     "kind": "integer",
     "min": 0
    },
    "text": {
     "kind": "string"
    },
    "nextCursor": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeLocation": {
   "kind": "object",
   "fields": {
    "path": {
     "kind": "string"
    },
    "line": {
     "kind": "integer",
     "min": 0
    },
    "column": {
     "kind": "integer",
     "min": 0
    },
    "endLine": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "endColumn": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    }
   }
  },
  "CodeHover": {
   "kind": "object",
   "fields": {
    "path": {
     "kind": "string"
    },
    "line": {
     "kind": "integer",
     "min": 0
    },
    "column": {
     "kind": "integer",
     "min": 0
    },
    "endLine": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "endColumn": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "display": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "documentation": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    }
   }
  },
  "CodeSemanticSkipped": {
   "kind": "object",
   "fields": {
    "symlinks": {
     "kind": "integer",
     "min": 0
    },
    "directories": {
     "kind": "integer",
     "min": 0
    }
   }
  },
  "CodeSemanticScope": {
   "kind": "object",
   "fields": {
    "files": {
     "kind": "integer",
     "min": 0
    },
    "bytes": {
     "kind": "integer",
     "min": 0
    },
    "entries": {
     "kind": "integer",
     "min": 0
    },
    "config": {
     "kind": "string"
    },
    "standardLibrary": {
     "kind": "boolean"
    },
    "excludedDirectories": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "string"
      }
     ]
    },
    "skipped": {
     "kind": "ref",
     "name": "CodeSemanticSkipped",
     "args": []
    }
   }
  },
  "CodeSemantic": {
   "kind": "object",
   "fields": {
    "operation": {
     "kind": "string"
    },
    "path": {
     "kind": "string"
    },
    "line": {
     "kind": "integer",
     "min": 0
    },
    "column": {
     "kind": "integer",
     "min": 0
    },
    "status": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "revision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "truncated": {
     "kind": "boolean"
    },
    "text": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "snapshot": {
     "kind": "string"
    },
    "engine": {
     "kind": "string"
    },
    "elapsedMs": {
     "kind": "integer",
     "min": 0
    },
    "items": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeLocation",
       "args": []
      }
     ]
    },
    "hover": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeHover",
      "args": []
     }
    },
    "scope": {
     "kind": "ref",
     "name": "CodeSemanticScope",
     "args": []
    }
   }
  },
  "CodeChildSession": {
   "kind": "object",
   "fields": {
    "sessionId": {
     "kind": "string"
    },
    "kind": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "status": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "modelId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "providerId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeChildHistoryItem": {
   "kind": "object",
   "fields": {
    "itemId": {
     "kind": "string"
    },
    "kind": {
     "kind": "string"
    },
    "status": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "tool": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "shortened": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "recordedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeChildHistory": {
   "kind": "object",
   "fields": {
    "mode": {
     "kind": "string"
    },
    "available": {
     "kind": "boolean"
    },
    "shortened": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "totalItems": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "omittedItems": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "items": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeChildHistoryItem",
       "args": []
      }
     ]
    }
   }
  },
  "CodeTokens": {
   "kind": "object",
   "fields": {
    "promptTokens": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "outputTokens": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    },
    "totalTokens": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    }
   }
  },
  "CodeChildWorktree": {
   "kind": "object",
   "fields": {
    "baseCommit": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "headCommit": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "ownership": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "cleanupPolicy": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "cleanupState": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "parentDirtyExcluded": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    }
   }
  },
  "CodeChildData": {
   "kind": "object",
   "fields": {
    "session": {
     "kind": "ref",
     "name": "CodeChildSession",
     "args": []
    },
    "history": {
     "kind": "ref",
     "name": "CodeChildHistory",
     "args": []
    },
    "tokens": {
     "kind": "ref",
     "name": "CodeTokens",
     "args": []
    },
    "worktree": {
     "kind": "ref",
     "name": "CodeChildWorktree",
     "args": []
    }
   }
  },
  "CodeChildInspection": {
   "kind": "object",
   "fields": {
    "sessionId": {
     "kind": "string"
    },
    "itemId": {
     "kind": "string"
    },
    "revision": {
     "kind": "integer",
     "min": 0
    },
    "childSessionId": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "readAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "data": {
     "kind": "ref",
     "name": "CodeChildData",
     "args": []
    }
   }
  },
  "CodeError": {
   "kind": "object",
   "fields": {
    "code": {
     "kind": "ref",
     "name": "CodeErrorCode",
     "args": []
    },
    "message": {
     "kind": "string"
    }
   }
  },
  "CodeRecentCapsuleCompaction": {
   "kind": "object",
   "fields": {
    "itemId": {
     "kind": "string"
    },
    "revision": {
     "kind": "integer",
     "min": 0
    }
   }
  },
  "CodeRecentCapsuleSourcesItem": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "hash": {
     "kind": "string"
    }
   }
  },
  "CodeRecentCapsule": {
   "kind": "object",
   "fields": {
    "version": {
     "kind": "integer",
     "min": 0
    },
    "projectId": {
     "kind": "string"
    },
    "taskId": {
     "kind": "string"
    },
    "sessionId": {
     "kind": "string"
    },
    "compaction": {
     "kind": "ref",
     "name": "CodeRecentCapsuleCompaction",
     "args": []
    },
    "count": {
     "kind": "integer",
     "min": 0
    },
    "section": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "sources": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeRecentCapsuleSourcesItem",
       "args": []
      }
     ]
    },
    "sourceDigest": {
     "kind": "string"
    },
    "digest": {
     "kind": "string"
    }
   }
  },
  "CodeModel": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "label": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "description": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeText",
      "args": []
     }
    },
    "efforts": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeList",
      "args": [
       {
        "kind": "string"
       }
      ]
     }
    },
    "defaultEffort": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "isDefault": {
     "kind": "optional",
     "inner": {
      "kind": "boolean"
     }
    },
    "contextLimit": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    }
   }
  },
  "CodeModelCatalog": {
   "kind": "object",
   "fields": {
    "source": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "models": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "ref",
       "name": "CodeModel",
       "args": []
      }
     ]
    },
    "status": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "reason": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "updatedAt": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeProjectCreateEvidence": {
   "kind": "object",
   "fields": {
    "projectId": {
     "kind": "string"
    }
   }
  },
  "CodeTaskSelectEvidence": {
   "kind": "object",
   "fields": {
    "projectId": {
     "kind": "string"
    },
    "taskId": {
     "kind": "string"
    }
   }
  },
  "CodeTaskRenameEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "title": {
     "kind": "string"
    }
   }
  },
  "CodeTaskFlagsEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "pinned": {
     "kind": "boolean"
    },
    "archived": {
     "kind": "boolean"
    }
   }
  },
  "CodeTaskDeleteEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "deleted": {
     "kind": "boolean"
    }
   }
  },
  "CodeSidebarMoveEvidence": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "kind": {
     "kind": "string"
    },
    "section": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "projectId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeInstructionsSetEvidence": {
   "kind": "object",
   "fields": {
    "projectId": {
     "kind": "string"
    },
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    }
   }
  },
  "CodeMemoriesSetEvidence": {
   "kind": "object",
   "fields": {
    "text": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    }
   }
  },
  "CodeLessonProposeEvidence": {
   "kind": "object",
   "fields": {
    "projectId": {
     "kind": "string"
    },
    "lessonId": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodeWorktreeCreateEvidence": {
   "kind": "object",
   "fields": {
    "projectId": {
     "kind": "string"
    },
    "worktreeId": {
     "kind": "string"
    },
    "branch": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodeWorktreeOpenEvidence": {
   "kind": "object",
   "fields": {
    "projectId": {
     "kind": "string"
    },
    "worktreeId": {
     "kind": "string"
    },
    "branch": {
     "kind": "string"
    }
   }
  },
  "CodeWorktreeSetupEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "checkId": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodeContextRecentPrepareEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "prepared": {
     "kind": "ref",
     "name": "CodeRecentCapsule",
     "args": []
    }
   }
  },
  "CodeContextRecentStageEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "digest": {
     "kind": "string"
    }
   }
  },
  "CodeContextRecentRemoveEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "stagedDigest": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeContextRecentPreferenceEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "enabled": {
     "kind": "boolean"
    }
   }
  },
  "CodeDraftSaveEvidence": {
   "kind": "object",
   "fields": {
    "owner": {
     "kind": "ref",
     "name": "Target",
     "args": []
    },
    "draft": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeDraft",
      "args": []
     }
    }
   }
  },
  "CodeImportDiscardEvidence": {
   "kind": "object",
   "fields": {
    "token": {
     "kind": "string"
    },
    "discarded": {
     "kind": "boolean"
    }
   }
  },
  "CodeImportRemoveEvidence": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "removed": {
     "kind": "boolean"
    }
   }
  },
  "CodePlanUpdateEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "plan": {
     "kind": "ref",
     "name": "CodeText",
     "args": []
    },
    "criteria": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "string"
      }
     ]
    },
    "approved": {
     "kind": "boolean"
    }
   }
  },
  "CodePlanApproveEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    },
    "approved": {
     "kind": "boolean"
    }
   }
  },
  "CodeReviewMarkEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "runId": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    },
    "path": {
     "kind": "string"
    },
    "reviewed": {
     "kind": "boolean"
    }
   }
  },
  "CodeReviewAcceptEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    },
    "checkpointId": {
     "kind": "string"
    }
   }
  },
  "CodeCheckpointRestoreEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "checkpointId": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    },
    "paths": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "string"
      }
     ]
    }
   }
  },
  "CodeActionsSaveEvidence": {
   "kind": "object",
   "fields": {
    "actionId": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    }
   }
  },
  "CodeActionsRunEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "checkId": {
     "kind": "string"
    },
    "actionId": {
     "kind": "string"
    },
    "definitionRevision": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodeValidationSaveEvidence": {
   "kind": "object",
   "fields": {
    "projectId": {
     "kind": "string"
    },
    "scripts": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "string"
      }
     ]
    }
   }
  },
  "CodeCheckCancelEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "checkId": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodePreviewStartEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "script": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodePreviewStopEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "stopped": {
     "kind": "boolean"
    }
   }
  },
  "CodePreviewInspectEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "revision": {
     "kind": "string"
    },
    "inspected": {
     "kind": "boolean"
    }
   }
  },
  "CodeRuntimeConnectEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "sessionId": {
     "kind": "string"
    },
    "transport": {
     "kind": "string"
    },
    "fullAccess": {
     "kind": "boolean"
    }
   }
  },
  "CodeRuntimeDisconnectEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "disconnected": {
     "kind": "boolean"
    },
    "cleanup": {
     "kind": "string"
    }
   }
  },
  "CodeRuntimeAccessEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "fullAccess": {
     "kind": "boolean"
    },
    "sessionId": {
     "kind": "string"
    }
   }
  },
  "CodeRuntimeOptionsEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "runOptions": {
     "kind": "ref",
     "name": "CodeRunOptions",
     "args": []
    }
   }
  },
  "CodeRuntimeModelsEvidence": {
   "kind": "object",
   "fields": {
    "catalog": {
     "kind": "ref",
     "name": "CodeModelCatalog",
     "args": []
    }
   }
  },
  "CodeMessageSendEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "receiptId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "runId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "messageId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "acceptance": {
     "kind": "string"
    }
   }
  },
  "CodeRuntimeInputEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "commandId": {
     "kind": "string"
    },
    "sessionId": {
     "kind": "string"
    },
    "userInputId": {
     "kind": "string"
    },
    "turnId": {
     "kind": "string"
    },
    "operation": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodeQueueAddEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "queuedId": {
     "kind": "string"
    },
    "revision": {
     "kind": "integer",
     "min": 0
    }
   }
  },
  "CodeQueueMoveEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "queuedId": {
     "kind": "string"
    },
    "beforeId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeQueueBeginEditEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "paused": {
     "kind": "boolean"
    },
    "queuedId": {
     "kind": "string"
    }
   }
  },
  "CodeQueueSendEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "queuedId": {
     "kind": "string"
    },
    "receiptId": {
     "kind": "string"
    },
    "runId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "acceptance": {
     "kind": "string"
    }
   }
  },
  "CodeQueueSteerEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "commandId": {
     "kind": "string"
    },
    "turnId": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "queuedId": {
     "kind": "string"
    }
   }
  },
  "CodeQueueRemoveEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "queuedId": {
     "kind": "string"
    },
    "removed": {
     "kind": "boolean"
    }
   }
  },
  "CodeQueuePauseEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "paused": {
     "kind": "boolean"
    }
   }
  },
  "CodeQueueResumeEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "queuedId": {
     "kind": "string"
    },
    "receiptId": {
     "kind": "string"
    },
    "runId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "acceptance": {
     "kind": "string"
    }
   }
  },
  "CodeMessageSteerEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "commandId": {
     "kind": "string"
    },
    "turnId": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodeChatForkEvidence": {
   "kind": "object",
   "fields": {
    "projectId": {
     "kind": "string"
    },
    "taskId": {
     "kind": "string"
    },
    "sourceTaskId": {
     "kind": "string"
    },
    "relation": {
     "kind": "string"
    }
   }
  },
  "CodeWorkflowSaveEvidence": {
   "kind": "object",
   "fields": {
    "workflowId": {
     "kind": "string"
    }
   }
  },
  "CodeWorkflowDeleteEvidence": {
   "kind": "object",
   "fields": {
    "workflowId": {
     "kind": "string"
    },
    "deleted": {
     "kind": "boolean"
    }
   }
  },
  "CodeWorkflowQueueEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "workflowId": {
     "kind": "string"
    },
    "requestId": {
     "kind": "string"
    },
    "digest": {
     "kind": "string"
    },
    "queuedIds": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "string"
      }
     ]
    }
   }
  },
  "CodeContextHandoffEvidence": {
   "kind": "object",
   "fields": {
    "sourceTaskId": {
     "kind": "string"
    },
    "targetTaskId": {
     "kind": "string"
    },
    "requestId": {
     "kind": "string"
    },
    "digest": {
     "kind": "string"
    },
    "queuedId": {
     "kind": "string"
    }
   }
  },
  "CodeGoalSetEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "objective": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodeGoalContinueEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "driverId": {
     "kind": "string"
    },
    "armed": {
     "kind": "boolean"
    },
    "maxRounds": {
     "kind": "integer",
     "min": 0
    },
    "deadline": {
     "kind": "integer",
     "min": 0
    }
   }
  },
  "CodeGoalPauseEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "armed": {
     "kind": "boolean"
    }
   }
  },
  "CodeReviewerCreateEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "parentTaskId": {
     "kind": "string"
    },
    "sourceRevision": {
     "kind": "string"
    },
    "receiptId": {
     "kind": "string"
    },
    "acceptance": {
     "kind": "string"
    }
   }
  },
  "CodeReviewerIntegrateEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "reviewerTaskId": {
     "kind": "string"
    },
    "sourceRevision": {
     "kind": "string"
    },
    "draft": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeDraft",
      "args": []
     }
    }
   }
  },
  "CodeReviewerCancelEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "reviewerTaskIds": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "string"
      }
     ]
    },
    "stopped": {
     "kind": "boolean"
    }
   }
  },
  "CodeChildSendEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "commandId": {
     "kind": "string"
    },
    "sessionId": {
     "kind": "string"
    },
    "itemId": {
     "kind": "string"
    },
    "revision": {
     "kind": "integer",
     "min": 0
    },
    "action": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodeChildRetryEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "commandId": {
     "kind": "string"
    },
    "sessionId": {
     "kind": "string"
    },
    "itemId": {
     "kind": "string"
    },
    "revision": {
     "kind": "integer",
     "min": 0
    },
    "action": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    },
    "childId": {
     "kind": "string"
    },
    "attempt": {
     "kind": "integer",
     "min": 0
    }
   }
  },
  "CodeSessionCompactEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "sessionId": {
     "kind": "string"
    },
    "turnId": {
     "kind": "string"
    },
    "commandId": {
     "kind": "string"
    },
    "admission": {
     "kind": "string"
    },
    "status": {
     "kind": "string"
    }
   }
  },
  "CodeSessionRecoverEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "choice": {
     "kind": "string"
    },
    "sessionId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeWorkStopEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "string"
    },
    "id": {
     "kind": "string"
    },
    "controlId": {
     "kind": "string"
    },
    "stopped": {
     "kind": "boolean"
    }
   }
  },
  "CodeActivityMarkEvidence": {
   "kind": "object",
   "fields": {
    "ids": {
     "kind": "ref",
     "name": "CodeList",
     "args": [
      {
       "kind": "string"
      }
     ]
    },
    "read": {
     "kind": "boolean"
    }
   }
  },
  "CodeRefreshEvidence": {
   "kind": "object",
   "fields": {
    "taskId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "revision": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "projectId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "CodeErrorClearEvidence": {
   "kind": "object",
   "fields": {
    "cleared": {
     "kind": "boolean"
    }
   }
  },
  "CodeInvalidation": {
   "kind": "object",
   "fields": {
    "revision": {
     "kind": "revision"
    },
    "changedTaskIds": {
     "kind": "array",
     "item": {
      "kind": "string"
     }
    },
    "resync": {
     "kind": "boolean"
    }
   }
  },
  "CodeQueueRunOptions": {
   "kind": "object",
   "fields": {
    "model": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "budget": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "reasoning": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "approval": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "ContentRef": {
   "kind": "object",
   "parameters": [],
   "fields": {
    "kind": {
     "kind": "ref",
     "name": "ContentRefKind",
     "args": []
    },
    "bodyRef": {
     "kind": "string"
    },
    "encoding": {
     "kind": "ref",
     "name": "ContentEncoding",
     "args": []
    },
    "bytes": {
     "kind": "integer",
     "min": 0
    },
    "characters": {
     "kind": "integer",
     "min": 0
    },
    "hash": {
     "kind": "string"
    },
    "records": {
     "kind": "optional",
     "inner": {
      "kind": "integer",
      "min": 0
     }
    }
   }
  },
  "CodePage": {
   "kind": "object",
   "parameters": [
    "T"
   ],
   "fields": {
    "items": {
     "kind": "array",
     "item": {
      "kind": "ref",
      "name": "CodeData",
      "args": [
       {
        "kind": "parameter",
        "name": "T"
       }
      ]
     }
    },
    "nextCursor": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    }
   }
  },
  "MutationReceipt": {
   "kind": "object",
   "parameters": [
    "T"
   ],
   "fields": {
    "operationId": {
     "kind": "string"
    },
    "method": {
     "kind": "ref",
     "name": "CodeMethod",
     "args": []
    },
    "target": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "Target",
      "args": []
     }
    },
    "outcome": {
     "kind": "ref",
     "name": "CodeOutcome",
     "args": []
    },
    "stateRevision": {
     "kind": "revision"
    },
    "value": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeData",
      "args": [
       {
        "kind": "parameter",
        "name": "T"
       }
      ]
     }
    },
    "error": {
     "kind": "optional",
     "inner": {
      "kind": "ref",
      "name": "CodeError",
      "args": []
     }
    }
   }
  },
  "LegacyAttachmentSummary": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "name": {
     "kind": "string"
    },
    "mime": {
     "kind": "string"
    }
   }
  },
  "LegacyMessagePreview": {
   "kind": "object",
   "fields": {
    "id": {
     "kind": "string"
    },
    "role": {
     "kind": "string"
    },
    "at": {
     "kind": "string"
    },
    "turnId": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "textPreview": {
     "kind": "string"
    },
    "previewIncomplete": {
     "kind": "boolean"
    },
    "captureTruncated": {
     "kind": "boolean"
    },
    "bodyRef": {
     "kind": "string"
    },
    "attachments": {
     "kind": "array",
     "item": {
      "kind": "ref",
      "name": "LegacyAttachmentSummary",
      "args": []
     }
    }
   }
  },
  "LegacyHistoryPage": {
   "kind": "object",
   "fields": {
    "messages": {
     "kind": "array",
     "item": {
      "kind": "ref",
      "name": "LegacyMessagePreview",
      "args": []
     }
    },
    "nextCursor": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "coverage": {
     "kind": "string"
    },
    "total": {
     "kind": "integer",
     "min": 0
    }
   }
  },
  "LegacyTextChunk": {
   "kind": "object",
   "fields": {
    "text": {
     "kind": "string"
    },
    "recordRevision": {
     "kind": "string"
    },
    "nextCursor": {
     "kind": "optional",
     "inner": {
      "kind": "string"
     }
    },
    "captureTruncated": {
     "kind": "boolean"
    },
    "coverage": {
     "kind": "string"
    }
   }
  },
  "LegacyAckReceipt": {
   "kind": "object",
   "fields": {
    "acknowledgedRevision": {
     "kind": "revision"
    }
   }
  },
  "LegacyShutdownReceipt": {
   "kind": "object",
   "fields": {
    "persistenceDrained": {
     "kind": "boolean"
    },
    "termination": {
     "kind": "string"
    }
   }
  },
  "CodeScope": {
   "kind": "union",
   "variants": [
    {
     "kind": "enum",
     "values": [
      "ordinary-code-v1"
     ]
    }
   ]
  },
  "CodeCredentialMode": {
   "kind": "union",
   "variants": [
    {
     "kind": "enum",
     "values": [
      "cli-owned"
     ]
    }
   ]
  },
  "CodeExecTransport": {
   "kind": "union",
   "variants": [
    {
     "kind": "enum",
     "values": [
      "exec"
     ]
    }
   ]
  },
  "CodePreviewStatusKind": {
   "kind": "union",
   "variants": [
    {
     "kind": "enum",
     "values": [
      "stopped"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "starting"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "running"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "failed"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "unavailable"
     ]
    }
   ]
  },
  "ContentRefKind": {
   "kind": "union",
   "variants": [
    {
     "kind": "enum",
     "values": [
      "contentRef"
     ]
    }
   ]
  },
  "ContentEncoding": {
   "kind": "union",
   "variants": [
    {
     "kind": "enum",
     "values": [
      "utf8"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "json"
     ]
    }
   ]
  },
  "CodeImageChunkKind": {
   "kind": "union",
   "variants": [
    {
     "kind": "enum",
     "values": [
      "imageChunk"
     ]
    }
   ]
  },
  "CodeContentChunkKind": {
   "kind": "union",
   "variants": [
    {
     "kind": "enum",
     "values": [
      "contentChunk"
     ]
    }
   ]
  },
  "CodeSectionValue": {
   "kind": "union",
   "variants": [
    {
     "kind": "ref",
     "name": "CodeSummarySection",
     "args": []
    },
    {
     "kind": "ref",
     "name": "CodeRuntimeSection",
     "args": []
    },
    {
     "kind": "ref",
     "name": "CodeQueueSection",
     "args": []
    },
    {
     "kind": "ref",
     "name": "CodeActivitySection",
     "args": []
    },
    {
     "kind": "ref",
     "name": "CodeReviewSection",
     "args": []
    },
    {
     "kind": "ref",
     "name": "CodeSessionSection",
     "args": []
    }
   ]
  },
  "CodeSection": {
   "kind": "union",
   "variants": [
    {
     "kind": "enum",
     "values": [
      "summary"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "runtime"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "queue"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "activity"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "review"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "session"
     ]
    }
   ]
  },
  "CodeTextChunk": {
   "kind": "union",
   "variants": [
    {
     "kind": "ref",
     "name": "CodeContentChunk",
     "args": []
    },
    {
     "kind": "ref",
     "name": "LegacyTextChunk",
     "args": []
    }
   ]
  },
  "CodeOutcome": {
   "kind": "union",
   "variants": [
    {
     "kind": "enum",
     "values": [
      "applied"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "rejected"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "unknown"
     ]
    }
   ]
  },
  "CodeErrorCode": {
   "kind": "union",
   "variants": [
    {
     "kind": "enum",
     "values": [
      "invalid"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "stale"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "conflict"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "unavailable"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "denied"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "unknown"
     ]
    },
    {
     "kind": "enum",
     "values": [
      "capacity"
     ]
    }
   ]
  },
  "UnavailableEvidence": {
   "kind": "union",
   "variants": []
  },
  "Target": {
   "kind": "object",
   "fields": {
    "projectId": {
     "kind": "id"
    },
    "taskId": {
     "kind": "union",
     "variants": [
      {
       "kind": "null"
      },
      {
       "kind": "id"
      }
     ]
    }
   }
  },
  "CodeMethod": {
   "kind": "enum",
   "values": [
    "hello",
    "history.read",
    "messageText.read",
    "state.ack",
    "shutdown",
    "code.snapshot",
    "code.projects.page",
    "code.tasks.page",
    "code.task.read",
    "code.project.create",
    "code.project.open",
    "code.project.select",
    "code.task.select",
    "code.task.create",
    "code.task.rename",
    "code.task.flags",
    "code.task.delete",
    "code.sidebar.move",
    "code.instructions.set",
    "code.memories.set",
    "code.lesson.propose",
    "code.lesson.decide",
    "code.worktrees.read",
    "code.worktree.create",
    "code.worktree.open",
    "code.worktree.recover",
    "code.worktree.archive",
    "code.worktree.restore",
    "code.worktree.setup",
    "code.history.find",
    "code.chats.search",
    "code.context.inspect",
    "code.context.recent.prepare",
    "code.context.recent.stage",
    "code.context.recent.remove",
    "code.context.recent.preference",
    "code.draft.save",
    "code.draft.transfer",
    "code.prompts.read",
    "code.prompts.park",
    "code.prompts.restore",
    "code.prompts.remove",
    "code.image.import",
    "code.image.read",
    "code.import.prepare",
    "code.import.read",
    "code.import.search",
    "code.import.confirm",
    "code.import.discard",
    "code.import.remove",
    "code.review.diff",
    "code.review.file",
    "code.review.filePage",
    "code.review.checkpoint",
    "code.review.run",
    "code.review.feedback",
    "code.output.read",
    "code.source.navigate",
    "code.plan.update",
    "code.plan.approve",
    "code.review.mark",
    "code.review.accept",
    "code.checkpoint.restore",
    "code.actions.read",
    "code.actions.save",
    "code.actions.run",
    "code.validation.save",
    "code.validation.run",
    "code.check.run",
    "code.check.cancel",
    "code.preview.start",
    "code.preview.stop",
    "code.preview.inspect",
    "code.runtime.connect",
    "code.runtime.disconnect",
    "code.runtime.access",
    "code.runtime.options",
    "code.runtime.models",
    "code.message.send",
    "code.runtime.approval",
    "code.runtime.input",
    "code.queue.add",
    "code.queue.move",
    "code.queue.beginEdit",
    "code.queue.edit",
    "code.queue.send",
    "code.queue.steer",
    "code.queue.remove",
    "code.queue.pause",
    "code.queue.resume",
    "code.queue.enabled",
    "code.message.steer",
    "code.chat.fork",
    "code.chat.side",
    "code.queue.side",
    "code.workflow.save",
    "code.workflow.delete",
    "code.workflow.queue",
    "code.context.handoff",
    "code.goal.set",
    "code.goal.continue",
    "code.goal.pause",
    "code.reviewer.create",
    "code.reviewer.integrate",
    "code.reviewer.cancel",
    "code.child.inspect",
    "code.child.send",
    "code.child.followup",
    "code.child.interrupt",
    "code.child.stop",
    "code.child.resume",
    "code.child.reopen",
    "code.child.close",
    "code.child.readResult",
    "code.child.retry",
    "code.child.skip",
    "code.session.compact",
    "code.session.recover",
    "code.work.stop",
    "code.mcp.read",
    "code.discovery.inspect",
    "code.activity.read",
    "code.activity.mark",
    "code.refresh",
    "code.error.clear"
   ]
  },
  "CodeText": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "string"
    }
   ]
  },
  "CodeList": {
   "kind": "ref",
   "name": "CodeData",
   "parameters": [
    "T"
   ],
   "args": [
    {
     "kind": "array",
     "item": {
      "kind": "parameter",
      "name": "T"
     }
    }
   ]
  }
 },
 "results": {
  "hello": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeHello",
     "args": []
    }
   ]
  },
  "history.read": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "LegacyHistoryPage",
     "args": []
    }
   ]
  },
  "messageText.read": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeTextChunk",
     "args": []
    }
   ]
  },
  "state.ack": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "LegacyAckReceipt",
     "args": []
    }
   ]
  },
  "shutdown": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "LegacyShutdownReceipt",
     "args": []
    }
   ]
  },
  "code.snapshot": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeSnapshot",
     "args": []
    }
   ]
  },
  "code.projects.page": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodePage",
     "args": [
      {
       "kind": "ref",
       "name": "CodeProject",
       "args": []
      }
     ]
    }
   ]
  },
  "code.tasks.page": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodePage",
     "args": [
      {
       "kind": "ref",
       "name": "CodeTask",
       "args": []
      }
     ]
    }
   ]
  },
  "code.task.read": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeSectionPage",
     "args": []
    }
   ]
  },
  "code.project.create": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeProjectCreateEvidence",
     "args": []
    }
   ]
  },
  "code.project.open": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeProjectCreateEvidence",
     "args": []
    }
   ]
  },
  "code.project.select": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeProjectCreateEvidence",
     "args": []
    }
   ]
  },
  "code.task.select": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeTaskSelectEvidence",
     "args": []
    }
   ]
  },
  "code.task.create": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeTaskSelectEvidence",
     "args": []
    }
   ]
  },
  "code.task.rename": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeTaskRenameEvidence",
     "args": []
    }
   ]
  },
  "code.task.flags": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeTaskFlagsEvidence",
     "args": []
    }
   ]
  },
  "code.task.delete": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeTaskDeleteEvidence",
     "args": []
    }
   ]
  },
  "code.sidebar.move": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeSidebarMoveEvidence",
     "args": []
    }
   ]
  },
  "code.instructions.set": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeInstructionsSetEvidence",
     "args": []
    }
   ]
  },
  "code.memories.set": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeMemoriesSetEvidence",
     "args": []
    }
   ]
  },
  "code.lesson.propose": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeLessonProposeEvidence",
     "args": []
    }
   ]
  },
  "code.lesson.decide": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeLessonProposeEvidence",
     "args": []
    }
   ]
  },
  "code.worktrees.read": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorktrees",
     "args": []
    }
   ]
  },
  "code.worktree.create": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorktreeCreateEvidence",
     "args": []
    }
   ]
  },
  "code.worktree.open": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorktreeOpenEvidence",
     "args": []
    }
   ]
  },
  "code.worktree.recover": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorktreeCreateEvidence",
     "args": []
    }
   ]
  },
  "code.worktree.archive": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorktreeCreateEvidence",
     "args": []
    }
   ]
  },
  "code.worktree.restore": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorktreeCreateEvidence",
     "args": []
    }
   ]
  },
  "code.worktree.setup": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorktreeSetupEvidence",
     "args": []
    }
   ]
  },
  "code.history.find": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeHistoryFind",
     "args": []
    }
   ]
  },
  "code.chats.search": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodePage",
     "args": [
      {
       "kind": "ref",
       "name": "CodeChatSearchRow",
       "args": []
      }
     ]
    }
   ]
  },
  "code.context.inspect": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeContext",
     "args": []
    }
   ]
  },
  "code.context.recent.prepare": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeContextRecentPrepareEvidence",
     "args": []
    }
   ]
  },
  "code.context.recent.stage": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeContextRecentStageEvidence",
     "args": []
    }
   ]
  },
  "code.context.recent.remove": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeContextRecentRemoveEvidence",
     "args": []
    }
   ]
  },
  "code.context.recent.preference": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeContextRecentPreferenceEvidence",
     "args": []
    }
   ]
  },
  "code.draft.save": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeDraftSaveEvidence",
     "args": []
    }
   ]
  },
  "code.draft.transfer": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeShelf",
     "args": []
    }
   ]
  },
  "code.prompts.read": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeShelf",
     "args": []
    }
   ]
  },
  "code.prompts.park": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeShelf",
     "args": []
    }
   ]
  },
  "code.prompts.restore": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeShelf",
     "args": []
    }
   ]
  },
  "code.prompts.remove": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeShelf",
     "args": []
    }
   ]
  },
  "code.image.import": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeImage",
     "args": []
    }
   ]
  },
  "code.image.read": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeImageChunk",
     "args": []
    }
   ]
  },
  "code.import.prepare": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeImportPreview",
     "args": []
    }
   ]
  },
  "code.import.read": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeImportRead",
     "args": []
    }
   ]
  },
  "code.import.search": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodePage",
     "args": [
      {
       "kind": "ref",
       "name": "CodeImportConversation",
       "args": []
      }
     ]
    }
   ]
  },
  "code.import.confirm": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeImportConfirmation",
     "args": []
    }
   ]
  },
  "code.import.discard": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeImportDiscardEvidence",
     "args": []
    }
   ]
  },
  "code.import.remove": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeImportRemoveEvidence",
     "args": []
    }
   ]
  },
  "code.review.diff": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeSourceFile",
     "args": []
    }
   ]
  },
  "code.review.file": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeFileReview",
     "args": []
    }
   ]
  },
  "code.review.filePage": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeFilePage",
     "args": []
    }
   ]
  },
  "code.review.checkpoint": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeCheckpoint",
     "args": []
    }
   ]
  },
  "code.review.run": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeRunReview",
     "args": []
    }
   ]
  },
  "code.review.feedback": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeFeedback",
     "args": []
    }
   ]
  },
  "code.output.read": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeOutput",
     "args": []
    }
   ]
  },
  "code.source.navigate": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeSemantic",
     "args": []
    }
   ]
  },
  "code.plan.update": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodePlanUpdateEvidence",
     "args": []
    }
   ]
  },
  "code.plan.approve": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodePlanApproveEvidence",
     "args": []
    }
   ]
  },
  "code.review.mark": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeReviewMarkEvidence",
     "args": []
    }
   ]
  },
  "code.review.accept": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeReviewAcceptEvidence",
     "args": []
    }
   ]
  },
  "code.checkpoint.restore": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeCheckpointRestoreEvidence",
     "args": []
    }
   ]
  },
  "code.actions.read": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeActions",
     "args": []
    }
   ]
  },
  "code.actions.save": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeActionsSaveEvidence",
     "args": []
    }
   ]
  },
  "code.actions.run": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeActionsRunEvidence",
     "args": []
    }
   ]
  },
  "code.validation.save": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeValidationSaveEvidence",
     "args": []
    }
   ]
  },
  "code.validation.run": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorktreeSetupEvidence",
     "args": []
    }
   ]
  },
  "code.check.run": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorktreeSetupEvidence",
     "args": []
    }
   ]
  },
  "code.check.cancel": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeCheckCancelEvidence",
     "args": []
    }
   ]
  },
  "code.preview.start": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodePreviewStartEvidence",
     "args": []
    }
   ]
  },
  "code.preview.stop": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodePreviewStopEvidence",
     "args": []
    }
   ]
  },
  "code.preview.inspect": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodePreviewInspectEvidence",
     "args": []
    }
   ]
  },
  "code.runtime.connect": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeRuntimeConnectEvidence",
     "args": []
    }
   ]
  },
  "code.runtime.disconnect": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeRuntimeDisconnectEvidence",
     "args": []
    }
   ]
  },
  "code.runtime.access": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeRuntimeAccessEvidence",
     "args": []
    }
   ]
  },
  "code.runtime.options": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeRuntimeOptionsEvidence",
     "args": []
    }
   ]
  },
  "code.runtime.models": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeRuntimeModelsEvidence",
     "args": []
    }
   ]
  },
  "code.message.send": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeMessageSendEvidence",
     "args": []
    }
   ]
  },
  "code.runtime.approval": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "UnavailableEvidence",
     "args": []
    }
   ]
  },
  "code.runtime.input": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeRuntimeInputEvidence",
     "args": []
    }
   ]
  },
  "code.queue.add": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeQueueAddEvidence",
     "args": []
    }
   ]
  },
  "code.queue.move": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeQueueMoveEvidence",
     "args": []
    }
   ]
  },
  "code.queue.beginEdit": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeQueueBeginEditEvidence",
     "args": []
    }
   ]
  },
  "code.queue.edit": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeQueueAddEvidence",
     "args": []
    }
   ]
  },
  "code.queue.send": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeQueueSendEvidence",
     "args": []
    }
   ]
  },
  "code.queue.steer": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeQueueSteerEvidence",
     "args": []
    }
   ]
  },
  "code.queue.remove": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeQueueRemoveEvidence",
     "args": []
    }
   ]
  },
  "code.queue.pause": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeQueuePauseEvidence",
     "args": []
    }
   ]
  },
  "code.queue.resume": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeQueueResumeEvidence",
     "args": []
    }
   ]
  },
  "code.queue.enabled": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeContextRecentPreferenceEvidence",
     "args": []
    }
   ]
  },
  "code.message.steer": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeMessageSteerEvidence",
     "args": []
    }
   ]
  },
  "code.chat.fork": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChatForkEvidence",
     "args": []
    }
   ]
  },
  "code.chat.side": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChatForkEvidence",
     "args": []
    }
   ]
  },
  "code.queue.side": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChatForkEvidence",
     "args": []
    }
   ]
  },
  "code.workflow.save": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorkflowSaveEvidence",
     "args": []
    }
   ]
  },
  "code.workflow.delete": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorkflowDeleteEvidence",
     "args": []
    }
   ]
  },
  "code.workflow.queue": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorkflowQueueEvidence",
     "args": []
    }
   ]
  },
  "code.context.handoff": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeContextHandoffEvidence",
     "args": []
    }
   ]
  },
  "code.goal.set": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeGoalSetEvidence",
     "args": []
    }
   ]
  },
  "code.goal.continue": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeGoalContinueEvidence",
     "args": []
    }
   ]
  },
  "code.goal.pause": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeGoalPauseEvidence",
     "args": []
    }
   ]
  },
  "code.reviewer.create": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeReviewerCreateEvidence",
     "args": []
    }
   ]
  },
  "code.reviewer.integrate": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeReviewerIntegrateEvidence",
     "args": []
    }
   ]
  },
  "code.reviewer.cancel": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeReviewerCancelEvidence",
     "args": []
    }
   ]
  },
  "code.child.inspect": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChildInspection",
     "args": []
    }
   ]
  },
  "code.child.send": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChildSendEvidence",
     "args": []
    }
   ]
  },
  "code.child.followup": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChildSendEvidence",
     "args": []
    }
   ]
  },
  "code.child.interrupt": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChildSendEvidence",
     "args": []
    }
   ]
  },
  "code.child.stop": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChildSendEvidence",
     "args": []
    }
   ]
  },
  "code.child.resume": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "UnavailableEvidence",
     "args": []
    }
   ]
  },
  "code.child.reopen": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChildSendEvidence",
     "args": []
    }
   ]
  },
  "code.child.close": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChildSendEvidence",
     "args": []
    }
   ]
  },
  "code.child.readResult": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChildSendEvidence",
     "args": []
    }
   ]
  },
  "code.child.retry": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChildRetryEvidence",
     "args": []
    }
   ]
  },
  "code.child.skip": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeChildRetryEvidence",
     "args": []
    }
   ]
  },
  "code.session.compact": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeSessionCompactEvidence",
     "args": []
    }
   ]
  },
  "code.session.recover": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeSessionRecoverEvidence",
     "args": []
    }
   ]
  },
  "code.work.stop": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeWorkStopEvidence",
     "args": []
    }
   ]
  },
  "code.mcp.read": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeMcp",
     "args": []
    }
   ]
  },
  "code.discovery.inspect": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodeDiscovery",
     "args": []
    }
   ]
  },
  "code.activity.read": {
   "kind": "ref",
   "name": "CodeData",
   "args": [
    {
     "kind": "ref",
     "name": "CodePage",
     "args": [
      {
       "kind": "ref",
       "name": "CodeActivity",
       "args": []
      }
     ]
    }
   ]
  },
  "code.activity.mark": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeActivityMarkEvidence",
     "args": []
    }
   ]
  },
  "code.refresh": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeRefreshEvidence",
     "args": []
    }
   ]
  },
  "code.error.clear": {
   "kind": "ref",
   "name": "MutationReceipt",
   "args": [
    {
     "kind": "ref",
     "name": "CodeErrorClearEvidence",
     "args": []
    }
   ]
  }
 }
});
// END GENERATED ORDINARY RESULT SCHEMAS
function wireValue(schema,value,label,depth=0,bindings={}){
 if(depth>64)invalid('Ordinary result nesting is too deep.');
 switch(schema.kind){
 case 'null':if(value!==null)invalid('Invalid '+label+'.');return;
 case 'optional':if(value===undefined||value===null)return;return wireValue(schema.inner,value,label,depth+1,bindings);
 case 'parameter':if(!bindings[schema.name])invalid('Missing result type parameter.');return wireValue(bindings[schema.name],value,label,depth+1,bindings);
 case 'ref':{
  if(schema.name==='CodeData')return wireValue({kind:'union',variants:[{kind:'ref',name:'ContentRef'},schema.args[0]]},value,label,depth+1,bindings);
  const type=RESULT_SCHEMAS.types[schema.name];if(!type)invalid('Unknown result type.');
  const inner={...bindings};(type.parameters??[]).forEach((name,index)=>{inner[name]=schema.args[index];});
  wireValue(type,value,label,depth+1,inner);resultFacts(schema.name,value,label,depth+1,inner);return;
 }
 case 'union':if(schema.variants.some(variant=>{try{wireValue(variant,value,label,depth+1,bindings);return true;}catch{return false;}}))return;invalid('Invalid '+label+'.');break;
 case 'array':if(!Array.isArray(value)||value.length>(label.endsWith('.methods')?125:100))invalid('Invalid bounded '+label+'.');for(const row of value)wireValue(schema.item,row,label+'.item',depth+1,bindings);return;
 case 'map':if(!value||typeof value!=='object'||Array.isArray(value)||Object.keys(value).length>125)invalid('Invalid '+label+'.');for(const [key,row] of Object.entries(value)){wireValue(schema.key,key,label+'.key',depth+1,bindings);wireValue(schema.value,row,label+'.value',depth+1,bindings);}return;
 case 'object':if(!value||typeof value!=='object'||Array.isArray(value)||Object.keys(value).some(key=>!Object.hasOwn(schema.fields,key)))invalid('Unknown '+label+' field.');for(const [key,field] of Object.entries(schema.fields))wireValue(field,value[key],label+'.'+key,depth+1,bindings);return;
 case 'string':if(typeof value!=='string'||Buffer.byteLength(value)>(label.endsWith('.base64')?87384:bindings.textChunk&&label.endsWith('.text')?32768:16384)||value.includes('\0'))invalid('Invalid '+label+'.');return;
 case 'integer':if(!Number.isSafeInteger(value)||value<schema.min)invalid('Invalid '+label+'.');return;
 case 'number':if(typeof value!=='number'||!Number.isFinite(value))invalid('Invalid '+label+'.');return;
 default:return validateCodeValue(schema,value,label);
 }
}
function resultFacts(name,value,label,depth,bindings){
 if(name==='CodeSnapshot'&&value.sourceError!=null&&(typeof value.sourceError!=='string'||value.sourceError.length===0||Buffer.byteLength(value.sourceError)>4096))invalid('Invalid bounded original controller error.');
 if(name==='CodeCapabilities'){
  for(const key of ['models','msp','appTools','publicWebMcp'])if(value[key]!==false)invalid('Unsupported ordinary capability.');
  if(new Set(value.methods).size!==value.methods.length||value.methods.some(method=>ordinaryCodeMethodDefinition(method).slice!=='C1a'))invalid('Ordinary method grant mismatch.');
  if(Object.keys(value.availability).length!==125||ORDINARY_CODE_METHODS.some(method=>!Object.hasOwn(value.availability,method)||value.availability[method].available!==value.methods.includes(method)))invalid('Ordinary availability mismatch.');
 }
 if(name==='CodeHello'){
  if(value.protocol!==2||value.generation!==bindings.outerGeneration||JSON.stringify(value.methods)!==JSON.stringify(value.capabilities.methods))invalid('Ordinary hello identity mismatch.');
 }
 if(name==='CodeRuntimeSection'){
  for(const key of ['modelsSupported','hooksSupported','questionsSupported','steeringSupported','childControlsSupported','compactionSupported','interactiveAvailable','workspaceTools'])if(value[key]!==undefined&&value[key]!==null&&value[key]!==false)invalid('Unsupported ordinary runtime capability.');
 }
 if(name==='CodeSectionPage'){
  const names={summary:'CodeSummarySection',runtime:'CodeRuntimeSection',queue:'CodeQueueSection',activity:'CodeActivitySection',review:'CodeReviewSection',session:'CodeSessionSection'};
  for(const item of value.items)if(item?.kind!=='contentRef')wireValue({kind:'ref',name:names[value.section]},item,label+'.section',depth+1,bindings);
 }
}
function bounded(value,key='',depth=0,textChunk=false){
 if(depth>64)invalid('Ordinary response nesting exceeds budget.');
 if(typeof value==='string'){
  const limit=key==='base64'?87384:textChunk&&key==='text'?32768:16384;if(Buffer.byteLength(value)>limit)invalid('Ordinary response text exceeds budget.');
 }else if(Array.isArray(value)){
  if(value.length>(key==='methods'?125:100))invalid('Ordinary response rows exceed budget.');value.forEach(row=>bounded(row,'',depth+1,textChunk));
 }else if(value&&typeof value==='object'){
  if(value.kind==='contentRef'&&(!/^code-content:.{1,4083}$/.test(value.bodyRef??'')||!/^[a-f0-9]{64}$/.test(value.hash??'')||!Number.isSafeInteger(value.bytes)||value.bytes<0||value.bytes>32*1024*1024||!Number.isSafeInteger(value.characters)||value.characters<0||value.characters>32*1024*1024))invalid('Invalid bounded content reference.');
  if(value.kind==='contentChunk'&&(!Number.isSafeInteger(value.offset)||!Number.isSafeInteger(value.totalCharacters)||value.offset<0||value.totalCharacters>32*1024*1024||typeof value.text!=='string'||value.text.length>8192||value.offset+value.text.length>value.totalCharacters))invalid('Invalid bounded content chunk.');
  if(value.kind==='imageChunk'&&(!Number.isSafeInteger(value.offset)||!Number.isSafeInteger(value.totalBytes)||value.offset<0||value.offset>value.totalBytes||value.totalBytes>8*1024*1024||typeof value.base64!=='string'||value.base64.length%4!==0||!/^[A-Za-z0-9+/=]*$/.test(value.base64)))invalid('Invalid bounded image chunk.');
  for(const [child,row] of Object.entries(value))bounded(row,child,depth+1,textChunk);
 }
}
export function validateOrdinaryCodeResponse(value,generation,expectedScope){
 return validateScopedResponse(value,generation,expectedScope,false);
}
// Decodes only the input receipt on the separately negotiated retained session.
// The exec-only worker still rejects positive results for this method.
export function validateRetainedCodeInputResponse(value,generation){
 if(value?.method!=='code.runtime.input')invalid('Wrong retained response method.');
 return validateScopedResponse(value,generation,ORDINARY_CODE_SCOPE,true);
}
export function validateRestrictedReviewerResponse(value,generation){
 if(!['code.reviewer.create','code.reviewer.cancel'].includes(value?.method))invalid('Wrong restricted reviewer method.');
 return validateScopedResponse(value,generation,ORDINARY_CODE_SCOPE,true);
}
export function validateRestrictedQueueResumeResponse(value,generation){
 if(value?.method!=='code.queue.resume')invalid('Wrong restricted queue method.');
 return validateScopedResponse(value,generation,ORDINARY_CODE_SCOPE,true);
}
export function validateRestrictedGoalContinueResponse(value,generation){
 if(value?.method!=='code.goal.continue')invalid('Wrong restricted goal method.');
 return validateScopedResponse(value,generation,ORDINARY_CODE_SCOPE,true);
}
export function validateRetainedCompactionResponse(value,generation){
 if(value?.method!=='code.session.compact')invalid('Wrong retained compaction method.');
 return validateScopedResponse(value,generation,ORDINARY_CODE_SCOPE,true);
}
export function validateRetainedSteeringResponse(value,generation){
 if(!['code.message.steer','code.queue.steer'].includes(value?.method))invalid('Wrong retained correction method.');
 return validateScopedResponse(value,generation,ORDINARY_CODE_SCOPE,true);
}
export function validateRetainedChildInspectionResponse(value,generation){
 if(value?.method!=='code.child.inspect')invalid('Wrong retained inspection method.');
 return validateScopedResponse(value,generation,ORDINARY_CODE_SCOPE,true);
}
export function validateRetainedChildControlResponse(value,generation){
 if(!['code.child.stop','code.child.interrupt','code.child.close','code.child.send','code.child.followup','code.child.readResult','code.child.reopen','code.child.retry','code.child.skip'].includes(value?.method))invalid('Wrong retained child control method.');
 return validateScopedResponse(value,generation,ORDINARY_CODE_SCOPE,true);
}
function validateScopedResponse(value,generation,expectedScope,retainedMutation){
 const entry=envelope(value,generation,expectedScope,'response');
 const unavailableReason=retainedMutation?null:entry.unavailableReason;
 if(Object.keys(value).length!==6||Object.hasOwn(value,'result')===Object.hasOwn(value,'error'))invalid('Response must contain exactly one result or error.');
 if(Object.hasOwn(value,'error')){
  wireValue({kind:'ref',name:'CodeError'},value.error,'error');
  if(unavailableReason&&(value.error.code!=='unavailable'||value.error.message!==unavailableReason))invalid('Unavailable ordinary method has no admitted result.');
 }else{
  if(unavailableReason)invalid('Unavailable ordinary method has no admitted result.');
  bounded(value.result,'',0,value.method==='messageText.read');
  if(Buffer.byteLength(JSON.stringify(value.result))>ORDINARY_CODE_LIMITS.pageBytes)invalid('Ordinary response exceeds page budget.');
  wireValue(RESULT_SCHEMAS.results[value.method],value.result,'result',0,{outerGeneration:generation,textChunk:value.method==='messageText.read'});
 }
 return value;
}
