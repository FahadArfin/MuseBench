// Portable fictional read, deliberately independent of ledger/store/provider owners.
import {financeSample,financeSummary} from '../shared/finance-model.mjs';
import {formatOrdinaryMoney} from './ordinary-finance-csv.mjs';

export function ordinaryFinanceExample(params,today=new Date().toISOString().slice(0,10)){
 if(!params||Object.getPrototypeOf(params)!==Object.prototype||Object.keys(params).join(',')!=='operation'||params.operation!=='finance-example')throw Error('Invalid example request.');
 const data=financeSample(today),month=today.slice(0,7),currency='USD',summary=financeSummary(data,{month,currency,today}),money=value=>formatOrdinaryMoney(value,currency);
 return {scope:'fictional-finance-example',month,currency,transactionCount:summary.transactionCount,
  formatted:{income:money(summary.income),spending:money(summary.spending),cashFlow:money(summary.cashFlow),assets:money(summary.assets),debt:money(summary.debt),netWorth:money(summary.netWorth)},
  accounts:data.accounts.map(account=>({name:account.name,type:account.type,currency:account.currency,balance:money(account.balanceMinor)})),
  months:summary.months.map(row=>({month:row.month,income:money(row.income),spending:money(row.spending)})),
  categories:summary.categories.map(row=>({category:row.category,amount:money(row.amountMinor)}))};
}
