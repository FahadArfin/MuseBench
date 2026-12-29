import {isDeepStrictEqual} from 'node:util';
import {utf8Prefix} from '../shared/native-host-protocol.mjs';
import {codeError} from '../shared/native-code-protocol.mjs';
const keys=['id','label','status','received','length','captureTruncated','sourceTruncated'];
export const outputMetadata=value=>Object.fromEntries(keys.map(key=>[key,value[key]]));
const unavailable=()=>{throw codeError('unavailable','The original retained output cannot be represented as bounded ordinary text.');};
// The original store reports a numeric original UTF-16 start, including -1.
// Map the end through case folding too: İ and i+combining-dot have different
// original lengths, even though the original literal search matches them.
function matchRange(text,start,query){
 const prefix=text.slice(0,start).toLowerCase().length,index=text.toLowerCase().indexOf(query.toLowerCase(),prefix);
 if(index<0)unavailable();const limit=index+query.toLowerCase().length;let original=0,folded=0,first=null;
 for(const char of text){const next=folded+char.toLowerCase().length;if(first===null&&index<next)first=original;if(limit<=next){if(first!==start)unavailable();return{offset:first,length:original+char.length-first};}folded=next;original+=char.length;}
 unavailable();
}
export function readOrdinaryCapturedOutput(read,params){
 const p={...params};if((p.query??'').length>200||(p.offset??0)>1048576)throw codeError('invalid','Use a literal query up to 200 UTF-16 units and a retained offset up to 1048576.');
 const value=read(p);if(!Array.isArray(value.items)||value.items.length>32)unavailable();
 const items=value.items.map(outputMetadata);
 if(!p.id){if(value.selected!==null)unavailable();return{items,selected:null};}
 const selected=value.selected;if(!selected||selected.id!==p.id||!items.some(row=>isDeepStrictEqual(row,outputMetadata(selected))))unavailable();
 let text=selected.text,offset=selected.offset;
 if(typeof text!=='string'||!Number.isSafeInteger(offset)||offset<0||!Number.isSafeInteger(selected.length)||selected.length>1048576)unavailable();
 if(text.length&&text.charCodeAt(0)>=0xdc00&&text.charCodeAt(0)<=0xdfff&&offset>0){const previous=read({taskId:p.taskId,id:p.id,offset:offset-1}),row=previous.selected;if(!row||!isDeepStrictEqual(outputMetadata(row),outputMetadata(selected))||row.offset!==offset-1)unavailable();text=row.text;offset=row.offset;}
 // Do not certify a partial driver-decoded body (for example embedded NUL)
 // as complete text merely because SQLite retained more original bytes.
 if(text.length<12000&&offset+text.length<selected.length)unavailable();
 if(text.length&&text.charCodeAt(text.length-1)>=0xd800&&text.charCodeAt(text.length-1)<=0xdbff)text=text.slice(0,-1);
 text=utf8Prefix(text,8192);
 if(!text.isWellFormed()||text.includes('\0')||offset+text.length>selected.length||!text.length&&offset<selected.length)unavailable();
 let match=null;
 if(p.query&&(!Number.isSafeInteger(selected.match)||selected.match< -1))unavailable();
 if(p.query&&selected.match>=0){if(!Number.isSafeInteger(selected.match)||selected.match<offset)unavailable();const range=matchRange(text,selected.match-offset,p.query);match={offset:offset+range.offset,length:range.length};}
 return{items,selected:{...outputMetadata(selected),offset,text,match}};
}
