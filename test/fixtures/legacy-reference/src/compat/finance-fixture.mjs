import { createFinanceStore } from '../finance/store.mjs';
import { createFinanceService } from '../finance/service.mjs';
import { createFinanceServiceAdapter } from './finance-service-adapter.mjs';
import { createFinanceProtection } from './finance-protection.mjs';
import { createFinanceHostEndpoint } from './finance-host-endpoint.mjs';
// Root validates this disposable profile path before construction. No default
// provider/account discovery is called, and no Electron runtime is imported.
export async function openFixtureFinance({ dir, generation, keys, imports }) {
    const protection = createFinanceProtection(keys);
    const store = await createFinanceStore({ dir, protection });
    const unavailable = () => { const e = Error('Provider unavailable in synthetic fixture.'); e.code = 'unavailable'; throw e; };
    const finance = createFinanceService({ store, clientFactory: unavailable, openExternal: unavailable });
    const adapter = createFinanceServiceAdapter({ finance, protection, generation, imports });
    const endpoint = createFinanceHostEndpoint({ adapter, generation });
    let closing;
    return { ...endpoint, fileRevision: () => finance.snapshot().revision, close() { return closing ??= (async () => { await endpoint.close(); await finance.close(); })(); } };
}
