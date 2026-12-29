// App-owned operation registry. Pages and request payloads cannot register code.
// The native manifest is produced at build time from these exact factories.
import {allowedPersonalURL} from '../../electron/personal-policy.mjs';
import {resolvePersonalAppearance} from '../../electron/personal-appearance.mjs';
import {META_APPS} from '../shared/meta-apps.mjs';

const registry = new Map();
const string = max => ({type: 'string', max});
const enumeration = values => ({enum: values});
const nullable = schema => ({any: [schema, enumeration([null])]});
const object = fields => ({type: 'object', fields});
const bool = {type: 'boolean'}, integer = {type: 'integer', min: 0, max: Number.MAX_SAFE_INTEGER};
const serviceAction = enumeration(['search', 'feed', 'library', 'settings', 'connections', 'whatsapp']);
const section = enumeration(['chats', 'ideas', 'goals']);
const item = object({section, target: object({type: enumeration(['main', 'link', 'title']), value: string(300)}), title: string(240)});
export const personalAppearances = ['dark', 'light'].flatMap(theme => ['small', 'medium', 'large'].flatMap(textSize => ['system', 'mono'].flatMap(font => [false, true].map(reducedMotion => ({theme, textSize, font, reducedMotion})))));
const schemas = {
  'auth.read': [], 'account.read': [{type: 'string', max: 2048, format: 'personal-url'}],
  'library.read': [section], 'library.prepare': [], 'library.activate': [item],
  'presentation.state': [enumeration(['search', 'feed', 'library'])],
  'presentation.action': [serviceAction, nullable({type: 'string', max: 2048, format: 'personal-url'})],
  'timeline.apply': [bool, enumeration(['dark', 'light'].map(theme => resolvePersonalAppearance({theme}).color)), enumeration([resolvePersonalAppearance().systemFont])],
  'fonts.reuse': [bool], 'fonts.install': [],
  'meta.ready': [], 'meta.dismiss': [], 'meta.action': [enumeration(['newChat', 'search', 'media', 'artifacts', 'scheduled', 'vibes'])],
  'meta.settings.cancel': [integer], 'meta.settings': [enumeration(['general', 'apps']), integer, integer],
  'meta.chats.read': [], 'meta.chats.open': [object({label: string(600), path: nullable(string(500))})],
  'meta.apps.cancel': [integer], 'meta.apps': [nullable(enumeration(META_APPS.map(a => a.id))), integer, integer],
  'meta.schedules.read': [], 'meta.schedules.activate': [{any: [object({}), object({id: string(24), title: string(240), timing: string(400), ambiguous: bool})]}, enumeration(['edit', 'options', 'new'])],
  'style.meta': [], 'style.muse': [enumeration(personalAppearances)], 'style.remove': [enumeration(['personal-style-meta', 'personal-style-muse'])],
};
function accepts(schema, value) {
  if (schema.any) return schema.any.some(s => accepts(s, value));
  if (schema.enum) return schema.enum.some(item => JSON.stringify(item) === JSON.stringify(value));
  if (schema.type === 'boolean') return typeof value === 'boolean';
  if (schema.type === 'integer') return Number.isSafeInteger(value) && value >= schema.min && value <= schema.max;
  if (schema.type === 'string') return typeof value === 'string' && value.length <= schema.max && !/[\u0000-\u001f\u007f]/.test(value) && (schema.format !== 'personal-url' || allowedPersonalURL(value));
  return schema.type === 'object' && value && typeof value === 'object' && !Array.isArray(value) && Object.keys(value).length === Object.keys(schema.fields).length && Object.entries(schema.fields).every(([key, s]) => Object.hasOwn(value, key) && accepts(s, value[key]));
}
export function registerPersonalScript(operation, factory, variants = null) {
  if (!Object.hasOwn(schemas, operation) || registry.has(operation) || typeof factory !== 'function') throw Error('Invalid Personal factory registration');
  registry.set(operation, {operation, schema: schemas[operation], factory, variants});
}
export function personalScript(operation, args = []) {
  const schema = schemas[operation];
  if (!registry.has(operation) || !Array.isArray(args) || args.length !== schema?.length || !schema.every((s, i) => accepts(s, args[i]))) throw Error('Invalid Personal script operation');
  return Object.freeze({operation, args: structuredClone(args)});
}
export async function executePersonalScript(contents, descriptor, gesture = false) {
  if (!descriptor || Object.keys(descriptor).length !== 2 || !Object.hasOwn(descriptor, 'operation') || !Object.hasOwn(descriptor, 'args')) throw Error('Invalid Personal script descriptor');
  const {operation, args} = personalScript(descriptor.operation, descriptor.args);
  if (typeof contents.runPersonalOperation === 'function') return contents.runPersonalOperation(operation, args);
  return contents.executeJavaScript(await registry.get(operation).factory(args), gesture);
}
export function registeredPersonalScripts() {return [...registry.values()];}

// Styles are packaged source data. The native path receives an enum appearance,
// never CSS or base64; Electron retains its original stylesheet API.
export async function insertPersonalStyle(contents, operation, args, css) {
  const descriptor = personalScript(operation, args);
  if (typeof contents.runPersonalOperation === 'function') return executePersonalScript(contents, descriptor);
  return contents.insertCSS(css, {cssOrigin: 'author'});
}
export async function removePersonalStyle(contents, key) {
  if (typeof contents.runPersonalOperation === 'function') return executePersonalScript(contents, personalScript('style.remove', [key]));
  return contents.removeInsertedCSS(key);
}
export function styleScript(id, css) {
  return `(()=>{if(!['https://muse.ai','https://www.meta.ai','https://meta.ai'].includes(location.origin))return null;document.getElementById(${JSON.stringify(id)})?.remove();const style=document.createElement('style');style.id=${JSON.stringify(id)};style.textContent=${JSON.stringify(css)};document.head.append(style);return ${JSON.stringify(id)};})()`;
}
registerPersonalScript('style.remove', args => `(()=>{document.getElementById(${JSON.stringify(args[0])})?.remove();return true;})()`);
