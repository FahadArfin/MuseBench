// Client for a retained native session already selected by its trusted owner.
// The caller supplies the session-bound exchange; this module opens no transport.
import {isDeepStrictEqual} from 'node:util';
import {createOrdinaryCodeRequest, validateOrdinaryCodeResponse, ORDINARY_CODE_METHODS} from './native-ordinary-code-protocol.mjs';
import {identifier} from './native-host-protocol.mjs';
import {projectMcpInventory} from '../runtime/mcp-inventory.mjs';

const scope = 'ordinary-code-v1';
function reader({generation,exchange},grant,admitted) {
    const methods = ['hello',admitted];
    identifier(generation,'generation');
    let serial = 0;
    let negotiated = false;
    async function request(method,params) {
        const requestId = 'read-' + (++serial);
        const wire = method === 'hello'
            ? {protocol:2,generation,kind:'request',requestId,method,params}
            : createOrdinaryCodeRequest({generation,requestId,method,params,expectedScope:scope});
        const reply = await exchange(wire);
        if (!reply || reply.protocol !== 2 || reply.kind !== 'response' || reply.generation !== generation ||
            reply.requestId !== requestId || reply.method !== method || Object.keys(reply).length !== 6 ||
            Object.hasOwn(reply,'result') === Object.hasOwn(reply,'error')) throw Error('Wrong retained Code response.');
        if (reply.error) {
            const code = ['unavailable','stale'].includes(reply.error.code) ? reply.error.code : 'invalid';
            throw Object.assign(Error('Retained Code request could not be completed.'),{code});
        }
        if (method === 'code.history.find') validateOrdinaryCodeResponse(reply,generation,scope);
        return reply.result;
    }
    return {
        async hello() {
            negotiated = false;
            const hello = await request('hello',{capabilities:[grant]});
            const caps = hello?.capabilities;
            if (hello?.generation !== generation || hello.protocol !== 2 || caps?.scope !== scope ||
                caps.grant !== grant || caps.transport !== 'msp' || caps.credentialMode !== 'cli-owned' ||
                caps.msp !== true || caps.appTools !== false || caps.publicWebMcp !== false || caps.models !== false ||
                caps.externalRuntimeAdapter?.available !== false || !isDeepStrictEqual(hello.methods,methods) ||
                !isDeepStrictEqual(caps.methods,methods) || !caps.availability ||
                Object.keys(caps.availability).length !== ORDINARY_CODE_METHODS.length ||
                !ORDINARY_CODE_METHODS.every(m => caps.availability[m]?.available === methods.includes(m))) {
                throw Error('Incomplete retained Code capability negotiation.');
            }
            negotiated = true;
            return hello;
        },
        async read(params) {
            if (!negotiated) throw Error('Negotiate the retained Code reader first.');
            return request(admitted,params);
        },
    };
}

export function createRetainedHistoryReader(options) {
    const channel=reader(options,'code.ordinary.retained.history.v1','code.history.find');
    return {hello:channel.hello,findChatHistory:channel.read};
}

export function createRetainedCodeReader(options) {
    const channel=reader(options,'code.ordinary.retained.read.v1','code.mcp.read');
    return {
        hello:channel.hello,
        async readMcpServers({taskId,sessionId}) {
            const result = await channel.read({taskId,sessionId});
            if (!result || result.sessionId !== sessionId || typeof result.readAt !== 'string' ||
                !Number.isFinite(Date.parse(result.readAt)) || new Date(result.readAt).toISOString() !== result.readAt ||
                !Number.isSafeInteger(result.omitted) || result.omitted < 0 ||
                !Array.isArray(result.servers) || result.servers.length > 200 || (result.omitted && result.servers.length !== 200)) {
                throw Error('Invalid retained MCP inventory.');
            }
            const expected = projectMcpInventory(result,sessionId);
            if (!isDeepStrictEqual(result,{...expected,readAt:result.readAt,omitted:result.omitted})) throw Error('Unexpected retained MCP inventory fields.');
            return result;
        },
    };
}
