import { identifier, HostError } from '../shared/native-host-protocol.mjs';
import { validateFinanceRequest, FINANCE_INLINE_BYTES } from '../shared/native-finance-protocol.mjs';
function envelope(value, generation, native = false) {
    if (value.protocol !== 2 || value.generation !== generation || value.kind !== (native ? 'finance.native.request' : 'domain.request') || value.domain !== 'finance' || Object.keys(value).length !== 7 || Object.keys(value).some(k => !['protocol', 'generation', 'kind', 'domain', 'requestId', 'method', 'params'].includes(k)))
        throw new HostError('rejected', 'Invalid Finance envelope.');
    identifier(value.requestId, 'request ID');
    if (!/^finance-[1-9][0-9]*-[1-9][0-9]*$/.test(value.requestId))
        throw new HostError('rejected', 'Invalid Finance owner.');
    if (Buffer.byteLength(JSON.stringify(value.params)) > FINANCE_INLINE_BYTES)
        throw new HostError('rejected', 'Finance inline budget exceeded.');
    if (!native)
        validateFinanceRequest(value.method, value.params);
    else if (value.method === 'confirmQuestion')
        validateFinanceRequest('finance.question.submit', value.params);
    else if (value.method === 'prepareFixtureV3') {
        if(!value.params||Object.keys(value.params).sort().join(',')!=='nonce,planSha256'||typeof value.params.planSha256!=='string'||!/^[a-f0-9]{64}$/.test(value.params.planSha256)||typeof value.params.nonce!=='string'||!/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(value.params.nonce))throw new HostError('rejected','Invalid private V3 preparation authority.');
    }
    else if (value.method === 'preparationBind' || value.method === 'prepareFixture') {
        const fields=value.method==='preparationBind'?['planSha256']:['grant','planSha256'];
        if(!value.params||Object.keys(value.params).length!==fields.length||fields.some(key=>!Object.hasOwn(value.params,key))||typeof value.params.planSha256!=='string'||!/^[a-f0-9]{64}$/.test(value.params.planSha256)||value.method==='prepareFixture'&&(typeof value.params.grant!=='string'||!value.params.grant||value.params.grant.length>128||!/^[A-Za-z0-9_-]+$/.test(value.params.grant)))throw new HostError('rejected','Invalid private preparation authority.');
    }
    else if (value.method !== 'revokeOwner' || !value.params || Object.keys(value.params).length)
        throw new HostError('unavailable', 'Native Finance capability unavailable.');
    return value;
}
export const validateFinanceEnvelope = (v, g) => envelope(v, g);
export const validateFinanceNativeEnvelope = (v, g) => envelope(v, g, true);
export function financeHostError(error) { const raw = error?.code; const code = raw === 'FINANCE_OUTCOME_UNKNOWN' ? 'unknown' : raw === 'FINANCE_OWNER_REVOKED' ? 'denied' : raw === 'FINANCE_UNAVAILABLE' ? 'unavailable' : ['unknown', 'unavailable', 'stale', 'rejected', 'denied'].includes(raw) ? raw : 'rejected'; return { code, message: code === 'unknown' ? 'Finance outcome unknown. Refresh before another action.' : 'Finance operation unavailable or rejected.' }; }
export function createFinanceHostEndpoint({ adapter, generation }) {
    identifier(generation, 'generation');
    let closed = false, closing;
    const revoked = new Set();
    function context(request) { const ownerId = 'native-finance-' + request.requestId.split('-')[1]; if (closed || revoked.has(ownerId))
        throw new HostError('denied', 'Finance owner closed.'); return { kind: 'native', ownerId, generation, requestId: request.requestId }; }
    return { request(request) { validateFinanceEnvelope(request, generation); return adapter.request(context(request), request.method, request.params); },
        native(request) { validateFinanceNativeEnvelope(request, generation); if(!['confirmQuestion','revokeOwner'].includes(request.method))throw new HostError('unavailable','Fixture preparation unavailable in ordinary Finance.'); const owner = context(request); if (request.method === 'confirmQuestion')
            return adapter.issueConsent(owner, request.params); adapter.revokeOwner(owner.ownerId); revoked.add(owner.ownerId); return { revoked: true }; },
        subscribe(listener) { return adapter.subscribeInvalidations(event => listener({ revision: String(event.revision) })); },
        close() { if (closing)
            return closing; closed = true; return closing = Promise.resolve().then(() => adapter.close()); }
    };
}
