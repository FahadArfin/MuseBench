import { randomUUID, createHash } from 'node:crypto';
import { FINANCE_INLINE_BYTES, validateFinanceRequest, canonicalQuestion, identity } from '../shared/native-finance-protocol.mjs';
import { financeSummary, financeQuestion, financeSample, currencyDigits } from '../shared/finance-model.mjs';
const clone = structuredClone;
const digest = q => createHash('sha256').update(q, 'utf8').digest('hex');
// Only aggregate detail is bounded. Totals always come unchanged from the source model.
function boundedSummary(s) {
    const result = clone(s);
    result.omitted = {};
    for (const [key, limit] of [['categories', 100], ['recurring', 30], ['possibleDuplicates', 30]]) {
        result.omitted[key] = Math.max(0, result[key].length - limit);
        result[key] = result[key].slice(0, limit);
    }
    while (JSON.stringify(result).length > 22000) {
        const key = ['categories', 'recurring', 'possibleDuplicates'].sort((a, b) => result[b].length - result[a].length)[0];
        if (!result[key].length)
            throw Error('Finance aggregate limit exceeded.');
        result[key].pop();
        result.omitted[key]++;
    }
    return result;
}
function safeState(s) {
    const { revision, configured, environment, protectedStorage, busy, link, items, accounts, budgets } = s;
    return {
        revision, configured, environment, protectedStorage, busy, link, items: items.map(({ id, source, institution, status, lastSync }) => ({
            id, source, institution, status, lastSync
        })), accounts, budgets, error: s.error ? 'The Finance operation failed. Review the connection and retry explicitly.' : null
    };
}
export function createFinanceServiceAdapter({ finance, protection, consent, questions, imports, secureInput, generation, now = () => Date.now() }) {
    identity(generation);
    let closed = false, mutating = false, preview = null;
    const cursors = new Map(), consents = new Map(), receipts = new Set(), listeners = new Set(), ownerEpochs = new Map();
    function auth(c) {
        if (closed)
            throw Error('Finance adapter closed.');
        if (c?.kind !== 'native' || c.generation !== generation)
            throw Error('Current native Finance authority required.');
        identity(c.ownerId);
        identity(c.requestId);
    }
    function live(c, epoch) {
        return !closed && c.generation === generation && (ownerEpochs.get(c.ownerId) ?? 0) === epoch;
    }
    function assertLive(c, epoch, dispatched = false) {
        if (live(c, epoch))
            return;
        const error = Error(dispatched ? 'Finance outcome unknown after owner closed or revoked; refresh before another action.' : 'Finance owner closed or revoked before dispatch.');
        error.code = dispatched ? 'FINANCE_OUTCOME_UNKNOWN' : 'FINANCE_OWNER_REVOKED';
        throw error;
    }
    // Every continuation checks the same admitted identity before using its result.
    // A source operation that has started cannot be reported as safely cancelled.
    async function awaitOwned(c, epoch, operation, dispatched = false) {
        assertLive(c, epoch);
        let result;
        try {
            result = await operation();
        }
        catch (error) {
            assertLive(c, epoch, dispatched);
            throw error;
        }
        assertLive(c, epoch, dispatched);
        return result;
    }
    function binding(c, p) {
        return {
            generation, ownerId: c.ownerId, summaryRevision: p.revision, month: p.month, currency: p.currency, questionHash: digest(canonicalQuestion(p.question))
        };
    }
    function current(rev) {
        const s = finance.snapshot();
        if (rev !== undefined && s.revision !== rev)
            throw Error('Stale Finance revision; refresh.');
        if (s.transactions.length > 25000)
            throw Error('Finance row limit exceeded.');
        return s;
    }
    function cursorRevision(revision) {
        if (!finance.transactionPageVersion)
            return current(revision).revision;
        const version = finance.transactionPageVersion();
        if (version.revision !== revision)
            throw Error('Stale Finance revision; refresh.');
        if (!Number.isSafeInteger(version.count) || version.count < 0 || version.count > 25000)
            throw Error('Finance row limit exceeded.');
        return version.revision;
    }
    function output(value) {
        if (Buffer.byteLength(JSON.stringify(value), 'utf8') > FINANCE_INLINE_BYTES)
            throw Error('Finance response limit exceeded.');
        return clone(value);
    }
    function summary(p, s) {
        return boundedSummary(financeSummary(s, p));
    }
    function issueConsent(c, p) {
        auth(c);
        validateFinanceRequest('finance.question.submit', {
            ...p, mode: 'muse'
        });
        current(p.revision);
        for (const [id, t] of consents)
            if (t.expires < now())
                consents.delete(id);
        if (consents.size >= 32)
            throw Error('Too many pending Finance confirmations.');
        const token = {
            id: randomUUID(), ...binding(c, p)
        };
        consents.set(token.id, {
            ...token, expires: now() + 60000
        });
        consent?.issued?.(clone(token));
        return clone(token);
    }
    return {
        issueConsent, subscribeInvalidations(fn) {
            listeners.add(fn);
            return () => listeners.delete(fn);
        }, async request(c, method, p) {
            auth(c);
            c = Object.freeze({
                ...c
            });
            p = clone(p);
            validateFinanceRequest(method, p);
            // Cleanup owns no money or summary mutation and must remain available
            // while the native display is refreshing or has lost its revision.
            const cleanupOnly = method === 'finance.command' && p.command.type === 'stopQuestion';
            const epoch = ownerEpochs.get(c.ownerId) ?? 0;
            // A continuation already owns the filtered snapshot. Only its revision and
            // the live source bound need rechecking before taking the next page.
            const continuingPage = method === 'finance.transactions.read' && p.cursor;
            const s = continuingPage ? null : current(cleanupOnly ? undefined : p.revision);
            if (method === 'finance.summary.read') {
                const data = p.sample ? {
                    ...s, ...financeSample(p.month + '-15'), configured: false, link: null, error: null
                } : s;
                return output({
                    ...safeState(data), sample: p.sample === true, currencyDigits: currencyDigits(p.currency), summary: summary(p, data)
                });
            }
            if (method === 'finance.transactions.read') {
                const revision = continuingPage ? cursorRevision(p.revision) : s.revision;
                const key = JSON.stringify([c.ownerId, generation, p.revision, p.month, p.currency, p.accountId ?? '', p.query ?? '', p.pageSize ?? 100, p.sample === true]);
                let page;
                if (p.cursor) {
                    page = cursors.get(p.cursor);
                    if (!page || page.key !== key || page.expires < now())
                        throw Error('Stale or foreign Finance cursor.');
                    cursors.delete(p.cursor);
                }
                else {
                    const query = (p.query ?? '').toLowerCase();
                    page = {
                        key, offset: 0, expires: now() + 300000, rows: (p.sample ? financeSample(p.month + '-15') : s).transactions.filter(t => t.date.startsWith(p.month) && t.currency === p.currency && (!p.accountId || t.accountId === p.accountId) && (!query || `${t.merchant} ${t.category}`.toLowerCase().includes(query))).sort((a, b) => b.date.localeCompare(a.date) || a.id.localeCompare(b.id))
                    };
                }
                const rows = page.rows.slice(page.offset, page.offset + (p.pageSize ?? 100));
                page.offset += rows.length;
                let nextCursor = null;
                if (page.offset < page.rows.length) {
                    if (cursors.size >= 8) {
                        for (const [k, v] of cursors)
                            if (v.expires < now())
                                cursors.delete(k);
                        if (cursors.size >= 8)
                            throw Error('Too many Finance snapshots.');
                    }
                    nextCursor = randomUUID();
                    cursors.set(nextCursor, page);
                }
                return output({
                    revision, rows, nextCursor, total: page.rows.length
                });
            }
            if (method === 'finance.question.submit') {
                const question = canonicalQuestion(p.question);
                if (p.mode === 'sample')
                    return output({
                        answer: financeQuestion(question, summary(p, financeSample(p.month + '-15'))), sample: true
                    });
                if (p.mode === 'local')
                    return output({
                        answer: financeQuestion(question, summary(p, s)), sample: false
                    });
                const token = consents.get(p.consentId), expected = binding(c, p);
                if (!token || token.expires < now() || Object.keys(expected).some(k => expected[k] !== token[k]))
                    throw Error('Fresh native Finance consent required.');
                consents.delete(token.id);
                if (!questions)
                    throw Error('Native Muse Finance questions unavailable.');
                const answer = await awaitOwned(c, epoch, () => questions.ask(question, summary(p, s)), true);
                assertLive(c, epoch, true);
                return output({
                    answer, sample: false
                });
            }
            const receipt = `${c.ownerId}\0${c.requestId}`;
            if (receipts.has(receipt))
                throw Error('Duplicate Finance mutation; do not replay.');
            if (receipts.size >= 10000)
                throw Error('Finance request receipt capacity reached; reopen the owner.');
            if (mutating)
                throw Error('Finance operation busy.');
            const cmd = p.command;
            receipts.add(receipt);
            mutating = true;
            try {
                if (!['state', 'clearError', 'stopQuestion', 'importCancel'].includes(cmd.type) && ((await awaitOwned(c, epoch, () => protection?.available?.())) !== true || s.protectedStorage !== true))
                    throw Error('Protected Finance storage unavailable.');
                assertLive(c, epoch);
                if (!cleanupOnly) current(p.revision);
                if (cmd.type === 'stopQuestion') {
                    await awaitOwned(c, epoch, () => questions?.stop(), true);
                    assertLive(c, epoch, true);
                    return {
                        revision: s.revision, stopped: !questions?.isBusy?.()
                    };
                }
                if (cmd.type === 'importPreview') {
                    preview = null;
                    if (!imports?.read)
                        throw Error('Native CSV picker unavailable.');
                    const file = await awaitOwned(c, epoch, () => imports.read(c, cmd.grant));
                    assertLive(c, epoch);
                    current(p.revision);
                    const result = finance.previewCsv(file.text, cmd.options, file.name);
                    preview = {
                        id: result.id, ownerId: c.ownerId, revision: p.revision
                    };
                    return output({
                        revision: s.revision, preview: result
                    });
                }
                if (['importCommit', 'importCancel'].includes(cmd.type) && (!preview || preview.id !== cmd.id || preview.ownerId !== c.ownerId || preview.revision !== p.revision))
                    throw Error('Stale or foreign Finance import preview.');
                let command = cmd;
                if (cmd.type === 'configureSecure') {
                    if (!secureInput?.consume)
                        throw Error('Native secure setup unavailable.');
                    const secret = await awaitOwned(c, epoch, () => secureInput.consume(c, cmd.grant));
                    assertLive(c, epoch);
                    current(p.revision);
                    command = {
                        type: 'configure', clientId: secret.clientId, secret: secret.secret, environment: secret.environment
                    };
                }
                const next = await awaitOwned(c, epoch, () => finance.command(command), true);
                assertLive(c, epoch, true);
                if (['importCommit', 'importCancel'].includes(cmd.type))
                    preview = null;
                return output(safeState(next));
            }
            finally {
                mutating = false;
                const revision = finance.snapshot().revision;
                if (revision !== s.revision) {
                    cursors.clear();
                    consents.clear();
                    for (const fn of listeners) {
                        try {
                            fn({
                                generation, revision
                            });
                        }
                        catch {
                        }
                    }
                }
            }
        }, revokeOwner(ownerId) {
            ownerEpochs.set(ownerId, (ownerEpochs.get(ownerId) ?? 0) + 1);
            for (const [id, t] of consents)
                if (t.ownerId === ownerId)
                    consents.delete(id);
            if (preview?.ownerId === ownerId)
                preview = null;
            cursors.clear();
        }, async close() {
            closed = true;
            preview = null;
            cursors.clear();
            consents.clear();
            listeners.clear();
            await questions?.close?.();
        }
    };
}
