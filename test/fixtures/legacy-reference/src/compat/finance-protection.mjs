import { AsyncLocalStorage } from 'node:async_hooks';
import { randomBytes, createCipheriv, createDecipheriv } from 'node:crypto';
import { frameByteLength, identifier } from '../shared/native-host-protocol.mjs';
const MAX_PLAIN = 20 * 1024 * 1024, MAX_CIPHER = 40 * 1024 * 1024, HEADER = 26, MAX_SEALED = 4096;
const fail = () => Error('Finance protection unavailable or denied. Existing data was preserved.');
function base64(text, max) {
    let bytes;
    try {
        if (typeof text !== 'string' || text.length > 4 * Math.ceil(max / 3) || !/^([A-Za-z0-9+/]{4})*([A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(text))
            throw fail();
        bytes = Buffer.from(text, 'base64');
        if (!bytes.length || bytes.length > max || bytes.toString('base64') !== text)
            throw fail();
        return bytes;
    }
    catch {
        bytes?.fill(0);
        throw fail();
    }
}
// Binary v1: magic, version, algorithm, sealed length, plaintext length, nonce,
// sealed key, GCM tag, ciphertext. Header + sealed key (including its identity)
// are authenticated together. Only 32-byte data keys use native user DPAPI.
function sealedKey(bytes) {
    if (bytes.length < 12 || bytes.subarray(0, 7).compare(Buffer.from([77, 66, 83, 80, 1, 1, 1])) !== 0 || bytes.readUInt32LE(7) !== bytes.length - 11)
        throw fail();
    return bytes;
}
export function createFinanceProtection(keys) {
    return {
        async available() {
            try {
                return (await keys.request('available', {})).available === true;
            }
            catch {
                return false;
            }
        },
        async encrypt(text) {
            let key, plain;
            try {
                if (typeof text !== 'string' || Buffer.byteLength(text) > MAX_PLAIN)
                    throw fail();
                plain = Buffer.from(text);
                key = randomBytes(32);
                const reply = await keys.request('sealKey', { key: key.toString('base64') });
                const sealed = sealedKey(base64(reply.sealed, MAX_SEALED));
                const header = Buffer.alloc(HEADER);
                header.write('MBFE');
                header[4] = 1;
                header[5] = 1;
                header.writeUInt32LE(sealed.length, 6);
                header.writeUInt32LE(plain.length, 10);
                randomBytes(12).copy(header, 14);
                const aad = Buffer.concat([header, sealed]);
                const cipher = createCipheriv('aes-256-gcm', key, header.subarray(14));
                cipher.setAAD(aad);
                const encrypted = Buffer.concat([cipher.update(plain), cipher.final()]);
                const out = Buffer.concat([aad, cipher.getAuthTag(), encrypted]);
                if (out.length > MAX_CIPHER)
                    throw fail();
                return out;
            }
            catch {
                throw fail();
            }
            finally {
                key?.fill(0);
                plain?.fill(0);
            }
        },
        async decrypt(bytes) {
            let key, plain, update, final;
            try {
                if (!Buffer.isBuffer(bytes) || bytes.length < HEADER + 17 || bytes.length > MAX_CIPHER || bytes.toString('ascii', 0, 4) !== 'MBFE' || bytes[4] !== 1 || bytes[5] !== 1)
                    throw fail();
                const sealedLength = bytes.readUInt32LE(6), length = bytes.readUInt32LE(10);
                if (!sealedLength || sealedLength > MAX_SEALED || length > MAX_PLAIN || bytes.length !== HEADER + sealedLength + 16 + length)
                    throw fail();
                const aad = bytes.subarray(0, HEADER + sealedLength), sealed = sealedKey(bytes.subarray(HEADER, HEADER + sealedLength));
                const reply = await keys.request('openKey', { sealed: sealed.toString('base64') });
                key = base64(reply.key, 32);
                if (key.length !== 32)
                    throw fail();
                const cipher = createDecipheriv('aes-256-gcm', key, bytes.subarray(14, 26));
                cipher.setAAD(aad);
                cipher.setAuthTag(bytes.subarray(aad.length, aad.length + 16));
                update = cipher.update(bytes.subarray(aad.length + 16));
                final = cipher.final();
                plain = Buffer.concat([update, final]);
                if (plain.length !== length)
                    throw fail();
                return plain.toString('utf8');
            }
            catch {
                throw fail();
            }
            finally {
                key?.fill(0);
                plain?.fill(0);
                update?.fill(0);
                final?.fill(0);
            }
        }
    };
}
// This object is private to the inherited host connection, never registered in
// editor or HTTP app-control methods. Capacity remains until matching settlement.
export function createFinanceKeyTransport({ generation, send, budget, onFatal }) {
    identifier(generation, 'generation');
    const owners = new AsyncLocalStorage();
    let next = 0, closed = false;
    const pending = new Map();
    const close = () => {
        closed = true;
        for (const e of pending.values()) {
            budget.release(e.bytes, e.parentRequestId);
            e.reject(fail());
        }
        pending.clear();
    };
    return { run(parentRequestId, operation) { return owners.run(parentRequestId, operation); }, request(method, params) {
            const parentRequestId = owners.getStore();
            if (!parentRequestId || closed || !['available', 'sealKey', 'openKey'].includes(method))
                return Promise.reject(fail());
            const frame = { protocol: 2, generation, kind: 'finance.protection.request', parentRequestId, requestId: `finance-key-${++next}`, method, params };
            const bytes = frameByteLength(frame);
            if (!budget.tryAcquire(bytes, parentRequestId))
                return Promise.reject(fail());
            return new Promise((resolve, reject) => {
                pending.set(frame.requestId, { method, parentRequestId, bytes, resolve, reject });
                if (send(frame) === false) {
                    close();
                    onFatal();
                }
            });
        },
        accept(frame) {
            try {
                const e = pending.get(frame.requestId);
                if (!e || frame.protocol !== 2 || frame.generation !== generation || frame.kind !== 'finance.protection.response' || frame.method !== e.method || frame.parentRequestId !== e.parentRequestId || Object.keys(frame).sort().join() !== ['protocol', 'generation', 'kind', 'requestId', 'parentRequestId', 'method', Object.hasOwn(frame, 'result') ? 'result' : 'error'].sort().join())
                    throw fail();
                if (Object.hasOwn(frame, 'error')) {
                    if (JSON.stringify(frame.error) !== '{"code":"unavailable"}')
                        throw fail();
                }
                else if (e.method === 'available') {
                    if (Object.keys(frame.result).join() !== 'available' || typeof frame.result.available !== 'boolean')
                        throw fail();
                }
                else {
                    const field = e.method === 'sealKey' ? 'sealed' : 'key';
                    if (Object.keys(frame.result).join() !== field)
                        throw fail();
                    let b;
                    try {
                        b = base64(frame.result[field], field === 'key' ? 32 : MAX_SEALED);
                        if (field === 'key' && b.length !== 32)
                            throw fail();
                    }
                    finally {
                        b?.fill(0);
                    }
                }
                pending.delete(frame.requestId);
                budget.release(e.bytes, e.parentRequestId);
                if (frame.error)
                    e.reject(fail());
                else
                    e.resolve(frame.result);
                return true;
            }
            catch {
                close();
                onFatal();
                return false;
            }
        }, close,
        async drain() { await Promise.all([...pending.values()].map(e => new Promise(resolve => { const ok = e.resolve, bad = e.reject; e.resolve = v => { ok(v); resolve(); }; e.reject = v => { bad(v); resolve(); }; }))); }
    };
}
