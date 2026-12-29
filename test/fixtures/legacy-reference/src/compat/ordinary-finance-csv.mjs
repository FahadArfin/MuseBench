import {parseFinanceCsv,formatOrdinaryMoney} from '../shared/finance-model.mjs';
export {formatOrdinaryMoney};

// A closed optional mapping; omitted mappings keep the original parser defaults.
export function validOrdinaryFinanceColumns(columns){
 const keys=['date','description','amount','category','type'];
 return columns!==null&&typeof columns==='object'&&!Array.isArray(columns)&&Object.getPrototypeOf(columns)===Object.prototype&&Object.keys(columns).length===5&&keys.every(key=>Object.hasOwn(columns,key)&&typeof columns[key]==='string'&&columns[key].length<=200&&!/[\x00-\x1f\x7f]/.test(columns[key])&&(['category','type'].includes(key)||columns[key].trim().length>0));
}
export function ordinaryFinanceColumnFields(params,fields){return [...fields,...(Object.hasOwn(params??{},'columns')?['columns']:[])].sort().join(',');}

// Ordinary preview only: no store, account, import or provider access.
export function ordinaryFinanceCsvPreview(params){
 if(!params||Object.getPrototypeOf(params)!==Object.prototype||Object.keys(params).sort().join(',')!==ordinaryFinanceColumnFields(params,['currency','operation','positive','text'])||(Object.hasOwn(params,'columns')&&!validOrdinaryFinanceColumns(params.columns))||params.operation!=='finance-preview'||typeof params.text!=='string'||Buffer.byteLength(params.text,'utf8')>65536||typeof params.currency!=='string'||params.currency.length>3||!['expense','income'].includes(params.positive))throw Error('Invalid preview request.');
 try{
  const parsed=parseFinanceCsv(params.text,{currency:params.currency,positive:params.positive,...(params.columns===undefined?{}:{columns:params.columns})});
  return {ok:true,count:parsed.rows.length,rows:parsed.rows.slice(0,30).map(row=>({date:row.date,description:row.merchant,category:row.category,flow:row.flow,amount:formatOrdinaryMoney(row.amountMinor,row.currency),currency:row.currency}))};
 }catch(error){return {ok:false,message:String(error?.message??'CSV could not be read.').slice(0,250)};}
}
