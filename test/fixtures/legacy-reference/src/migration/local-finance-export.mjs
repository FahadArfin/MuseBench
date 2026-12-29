import {createHash, randomUUID} from 'node:crypto';
import {lstat, mkdir, open, realpath} from 'node:fs/promises';
import path from 'node:path';
import {REGISTRY_FINGERPRINT} from './store-registry.mjs';
import {createFinanceProtection} from '../compat/finance-protection.mjs';
import {financeDate} from '../shared/finance-model.mjs';

const digest = bytes => createHash('sha256').update(bytes).digest('hex');
const invalid = () => Error('This protected ledger cannot be exported safely.');
const exact = (row, keys) => row && typeof row === 'object' && !Array.isArray(row)
  && Object.keys(row).length === keys.length && keys.every(key => Object.hasOwn(row, key));
const itemKeys = ['id','source','institution','status','lastSync','error'];
const accountKeys = ['id','itemId','name','mask','type','currency','balanceMinor','balanceAt'];
const transactionKeys = ['id','itemId','accountId','date','merchant','amountMinor','category','flow','pending','currency'];

export function localFinanceSelection(record, allowEmpty = false) {
  if (!record || record.version !== 1 || !Number.isSafeInteger(record.revision) || record.revision < 0
      || !Array.isArray(record.items) || !Array.isArray(record.accounts) || !Array.isArray(record.transactions)
      || !record.budgets || Array.isArray(record.budgets) || typeof record.budgets !== 'object') throw invalid();
  const items = record.items.filter(item => item.source === 'csv');
  const sources = new Set(items.map(item => item.id));
  const accounts = record.accounts.filter(account => sources.has(account.itemId));
  const transactions = record.transactions.filter(row => sources.has(row.itemId));
  const links = new Map(accounts.map(account => [account.id,account]));
  const budgets = Object.entries(record.budgets);
  const text = (value, max) => typeof value === 'string' && value.length > 0 && value.length <= max && !/[\x00-\x1f\x7f]/.test(value);
  const code = value => typeof value === 'string' && /^[A-Z]{3}$/.test(value);
  const originalDate = value => { try { return financeDate(value)===value; } catch { return false; } };
  const originalTime = value => { try { return new Date(value).toISOString()===value; } catch { return false; } };
  if (items.length > 16 || accounts.length > 100 || transactions.length > 25000 || budgets.length > 100
      || (!allowEmpty && !items.length && !budgets.length) || sources.size !== items.length || links.size !== accounts.length
      || items.some(item => !exact(item,itemKeys) || !text(item.id,250) || !text(item.institution,180)
        || item.status !== 'imported' || item.error !== null || !text(item.lastSync,24) || !originalTime(item.lastSync))
      || accounts.some(a => !exact(a,accountKeys) || !text(a.id,250) || !text(a.name,180) || a.mask !== ''
        || a.type !== 'imported' || !code(a.currency) || a.balanceMinor !== null || a.balanceAt !== null)
      || transactions.some(row => !exact(row,transactionKeys) || !text(row.id,250) || links.get(row.accountId)?.itemId !== row.itemId
        || links.get(row.accountId)?.currency !== row.currency || !Number.isSafeInteger(row.amountMinor)
        || !text(row.merchant,400) || !text(row.category,80) || !originalDate(row.date)
        || !['expense','income','refund','transfer'].includes(row.flow) || typeof row.pending !== 'boolean')
      || new Set(transactions.map(row => row.id)).size !== transactions.length
      || budgets.some(([key,n]) => !code(key.slice(0,3)) || key[3] !== ':' || !text(key.slice(4),80)
        || key.slice(4)!==key.slice(4).trim() || !Number.isSafeInteger(n) || n < 0 || n > 1e12)) throw invalid();
  // A fresh client identity prevents relinking the destination to the source's
  // provider identity. Fixed fields and exact local row shapes exclude credentials.
  return {version:1,revision:record.revision,clientUserId:randomUUID(),config:null,items,accounts,transactions,
    budgets:Object.fromEntries(budgets),link:null};
}

function savedStatements(record) {
  const items=record.items.filter(item=>item.source==='plaid').map(({id,institution,lastSync})=>({id,institution,lastSync}));
  const ids=new Set(items.map(row=>row.id));
  const project=(rows,fields)=>rows.filter(row=>ids.has(row.itemId)).map(row=>Object.fromEntries(fields.map(key=>{
    const value=row[key];if(!Object.hasOwn(row,key)||value!==null&&!['string','number','boolean'].includes(typeof value))throw invalid();
    return [key,value];
  })));
  if (!items.length || items.length>16 || items.some(item=>typeof item.id!=='string'||typeof item.institution!=='string'||item.lastSync!==null&&typeof item.lastSync!=='string')) throw invalid();
  return {format:'musebench-disconnected-statements-v1',items,accounts:project(record.accounts,accountKeys),transactions:project(record.transactions,transactionKeys)};
}

async function writeNew(filename, bytes) {
  const file = await open(filename, 'wx', 0o600);
  try { await file.writeFile(bytes); await file.sync(); } finally { await file.close(); }
}

export async function exportLocalFinance({store, parent, keys, includeStatements=false}) {
  const original = store.ciphertextDigest();
  if (!store.available || !original || await store.readCiphertextDigest() !== original) throw invalid();
  const originalLedger=store.read();
  const statements=includeStatements?savedStatements(originalLedger):null;
  const ledger = localFinanceSelection(originalLedger,!!statements);
  const stageId = randomUUID().replaceAll('-','');
  const exportRecord = statements ? {format:'musebench-local-finance-transfer-v2',stageId,ledger,statements}
    : {format:'musebench-local-finance-transfer-v1',stageId,ledger};
  const cipher = await createFinanceProtection(keys).encrypt(JSON.stringify(exportRecord));
  if (cipher.length > 16*1024*1024 || await store.readCiphertextDigest() !== original) throw invalid();
  const base = path.resolve(parent);
  const same = (a,b) => process.platform === 'win32' ? a.toLowerCase() === b.toLowerCase() : a === b;
  if (!path.isAbsolute(parent) || !(await lstat(base)).isDirectory() || !same(await realpath(base),base)) throw invalid();
  const root = path.join(base,'MuseBench-Finance-'+stageId);
  await mkdir(root,{mode:0o700});
  const stage = path.join(root,'stages',stageId);
  await mkdir(path.join(stage,'data'), {recursive:true,mode:0o700});
  await writeNew(path.join(root,'.storage-owner.lock'), '');
  await writeNew(path.join(stage,'data','finance-local.mbfe'), cipher);
  const manifest = {schemaVersion:1,transactionId:stageId,scope:'portable-local-finance-v1',registryFingerprint:REGISTRY_FINGERPRINT,
    sourceGeneration:stageId,stageDirectory:stage,dbs:[],issues:[],references:{externalRoots:[]},
    assets:[{path:'finance-local.mbfe',destination:'data/finance-local.mbfe',bytes:cipher.length,sha256:digest(cipher),
      storeId:'finance-local-export',kind:'encrypted',disposition:'explicit-export'}]};
  await writeNew(path.join(stage,'snapshot-manifest.json'), JSON.stringify(manifest));
  if (await store.readCiphertextDigest() !== original) throw invalid();
  // The completion marker is written last. Partial output is never importable.
  await writeNew(path.join(root,'migration-fixture.json'), JSON.stringify({schemaVersion:1,purpose:'MuseBench disposable storage migration fixture'}));
  return {root,stage};
}
