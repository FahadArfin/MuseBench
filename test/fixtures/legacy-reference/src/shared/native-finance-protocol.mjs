// Closed native wire contract. The existing Finance service owns data and calculations.
export const FINANCE_INLINE_BYTES = 128 * 1024;
export const FINANCE_METHODS = Object.freeze(['finance.summary.read', 'finance.transactions.read', 'finance.command', 'finance.question.submit']);
export function fields(value, allowed, required = allowed) {
    if (!value || typeof value !== 'object' || Array.isArray(value) || Object.keys(value).some(k => !allowed.includes(k)) || required.some(k => !Object.hasOwn(value, k)))
        throw Error('Invalid Finance fields.');
}
export function identity(v) {
    if (typeof v !== 'string' || !v || v.length > 256 || /[\x00-\x1f]/.test(v))
        throw Error('Invalid Finance identity.');
    return v;
}
export function revision(v) {
    if (!Number.isSafeInteger(v) || v < 0)
        throw Error('Invalid Finance revision.');
}
export function scope(p) {
    if (typeof p.month !== 'string' || !/^\d{4}-(0[1-9]|1[0-2])$/.test(p.month) || typeof p.currency !== 'string' || !(/^[A-Z]{3}$/.test(p.currency)))
        throw Error('Invalid Finance month or currency.');
}
export function canonicalQuestion(q) {
    if (typeof q !== 'string' || !q.trim() || q.length > 2000 || /[\x00-\x08\x0b\x0c\x0e-\x1f]/.test(q))
        throw Error('Invalid Finance question.');
    return q.trim();
}
const commands = {
    state: [], link: ['itemId'], finishLink: [], cancelLink: ['acknowledgeUnknown'], sync: ['itemId'], unlink: ['itemId'], budget: ['currency', 'category', 'amountMinor'], importPreview: ['grant', 'options'], importCommit: ['id'], importCancel: ['id'], forget: [], clearError: [], stopQuestion: [], configureSecure: ['grant']
};
export function validateFinanceRequest(method, p) {
    if (!FINANCE_METHODS.includes(method))
        throw Error('Unknown Finance method.');
    if (method === 'finance.summary.read') {
        fields(p, ['month', 'currency', 'sample'], ['month', 'currency']);
        scope(p);
        if (p.sample !== undefined && typeof p.sample !== 'boolean')
            throw Error('Invalid sample.');
    }
    if (method === 'finance.transactions.read') {
        fields(p, ['revision', 'month', 'currency', 'accountId', 'query', 'cursor', 'pageSize', 'sample'], ['revision', 'month', 'currency']);
        scope(p);
        revision(p.revision);
        if (p.sample !== undefined && typeof p.sample !== 'boolean')
            throw Error('Invalid sample.');
        for (const key of ['accountId', 'cursor'])
            if (p[key] !== undefined)
                identity(p[key]);
        if (p.query !== undefined && (typeof p.query !== 'string' || p.query.length > 200))
            throw Error('Invalid query.');
        if (p.pageSize !== undefined && (!Number.isInteger(p.pageSize) || p.pageSize < 1 || p.pageSize > 100))
            throw Error('Invalid page size.');
    }
    if (method === 'finance.question.submit') {
        fields(p, ['revision', 'month', 'currency', 'question', 'mode', 'consentId'], ['revision', 'month', 'currency', 'question', 'mode']);
        scope(p);
        revision(p.revision);
        canonicalQuestion(p.question);
        if (!['local', 'sample', 'muse'].includes(p.mode))
            throw Error('Invalid question mode.');
        if (p.consentId !== undefined)
            identity(p.consentId);
    }
    if (method === 'finance.command') {
        fields(p, ['revision', 'command']);
        revision(p.revision);
        const c = p.command;
        if (!c || !Object.hasOwn(commands, c.type))
            throw Error('Invalid Finance command.');
        fields(c, ['type', ...commands[c.type]], ['type']);
        for (const key of ['id', 'itemId', 'grant'])
            if (c[key] !== undefined)
                identity(c[key]);
        if (['unlink', 'importCommit', 'importCancel'].includes(c.type))
            identity(c[c.type === 'unlink' ? 'itemId' : 'id']);
        if (['importPreview', 'configureSecure'].includes(c.type))
            identity(c.grant);
        if (c.type === 'cancelLink' && c.acknowledgeUnknown !== undefined && typeof c.acknowledgeUnknown !== 'boolean')
            throw Error('Invalid acknowledgment.');
        if (c.type === 'budget' && (typeof c.currency !== 'string' || !/^[A-Z]{3}$/.test(c.currency) || typeof c.category !== 'string' || !c.category.trim() || c.category.length > 80 || !Number.isSafeInteger(c.amountMinor) || c.amountMinor < 0 || c.amountMinor > 1e12))
            throw Error('Invalid budget integer range.');
        if (c.type === 'importPreview') {
            fields(c.options, ['currency', 'accountName', 'positive', 'columns'], ['currency', 'accountName']);
            if (typeof c.options.currency !== 'string' || !/^[A-Z]{3}$/.test(c.options.currency) || typeof c.options.accountName !== 'string' || !c.options.accountName.trim() || c.options.accountName.length > 80)
                throw Error('Invalid CSV options.');
            if (c.options.positive !== undefined && !['expense', 'income'].includes(c.options.positive))
                throw Error('Invalid CSV sign.');
            if (c.options.columns) {
                fields(c.options.columns, ['date', 'description', 'amount', 'category', 'type'], ['date', 'description', 'amount']);
                if (Object.values(c.options.columns).some(v => typeof v !== 'string' || v.length > 200))
                    throw Error('Invalid CSV columns.');
            }
        }
    }
    return p;
}
