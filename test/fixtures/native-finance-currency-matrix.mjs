import {createHash} from 'node:crypto';
import {currencyDigits, formatOrdinaryMoney} from '../../src/shared/finance-model.mjs';

const letters = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ';
const values = [-0, 0, -1, 12345678901, Number.MAX_SAFE_INTEGER, -Number.MAX_SAFE_INTEGER];
const digest = createHash('sha256');
let count = 0;
for (const first of letters) for (const second of letters) for (const third of letters) {
  const code = first + second + third;
  digest.update(JSON.stringify([code, currencyDigits(code), ...values.map(value => formatOrdinaryMoney(value, code))]) + '\n');
  count++;
}
const invalid = ['usd', 'USD ', 'USＤ', 'I\u0307R', '€', '\u0000AA'];
for (const code of invalid) {
  let rejected = false;
  try { currencyDigits(code); } catch { rejected = true; }
  if (!rejected) throw Error('Unexpected currency admission');
}
console.log(JSON.stringify({count, sha256: digest.digest('hex'), invalid, collator: new Intl.Collator().resolvedOptions()}));
