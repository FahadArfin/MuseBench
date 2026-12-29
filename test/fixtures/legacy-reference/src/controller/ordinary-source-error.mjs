import {isDeepStrictEqual} from 'node:util';
import {codeError} from '../shared/native-code-protocol.mjs';
export const boundedSourceError=state=>typeof state.error==='string'&&state.error.length>0&&Buffer.byteLength(state.error)<=4096&&!state.error.includes('\0')?state.error:null;
export function captureSourceError(state,selection,value){const error=boundedSourceError(state);return error&&value.sourceError===error&&selection.target?{selection:structuredClone(selection),error}:null;}
export function assertSourceError(p,review,state,selection){if(!review||review.assertCurrent()!==true||!isDeepStrictEqual(selection,review.selection)||!isDeepStrictEqual(p.target,selection.target)||p.expected.selection!==selection.selection||boundedSourceError(state)!==review.error)throw codeError('stale','Read the current original controller error before dismissing it.');}
