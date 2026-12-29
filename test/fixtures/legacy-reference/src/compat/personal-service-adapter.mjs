// Host-owned Personal coordinator. Nothing in this object is exposed to a page.
// The view factory owns actual WebView2 controllers and the profile lease. Its
// private contents facade must map source operations to the sealed native
// catalog; never implement a public script/URL/DOM transport endpoint.
import * as sourcePolicy from '../../electron/personal-policy.mjs';
import {createPersonalCatalog} from '../../electron/personal-catalog.mjs';
import {createPersonalAccountSync} from '../../electron/personal-account-sync.mjs';
import {readPersonalAuth} from '../../electron/personal-auth.mjs';
import {readMetaAccount} from '../../electron/personal-account.mjs';
import {preparePersonalCollection, readPersonalCollection, activatePersonalItem} from '../../electron/personal-library.mjs';
import {applyPersonalPresentation, runPersonalAction} from '../../electron/personal-presentation.mjs';
import {runMetaAction, runMetaSettings} from '../../electron/meta-navigation.mjs';
import {readMetaChatRows, normalizeMetaChatRows, openMetaChatRow} from '../../electron/meta-chat-history.mjs';
import {readMetaApps, connectMetaApp} from '../../electron/meta-apps.mjs';
import {scheduledDocument, readMetaSchedules, activateMetaSchedule} from '../../electron/meta-schedules.mjs';
import {unknownMetaApps} from '../shared/meta-apps.mjs';
import {createHash} from 'node:crypto';
import {mergeMetaChatPins} from '../../electron/meta-chat-pins.mjs';

export const PERSONAL_PARTITION = 'musebench-personal-muse';
const sections = {bot: 'chats', ideas: 'ideas', goals: 'goals'};
const destinations = {chats: 'bot', ideas: 'ideas', goals: 'goals'};
const clean = (value, max = 240) => typeof value === 'string' ? value.replace(/[\u0000-\u001f\u007f]/g, ' ').slice(0, max) : '';
const identity = value => typeof value === 'string' && /^[A-Za-z0-9_-]{1,128}$/.test(value);
const safeProfile = value => value && typeof value.accountId === 'string' && /^meta:[a-f0-9]{64}$/.test(value.accountId)
  ? {accountId: value.accountId, displayName: clean(value.displayName), accountName: clean(value.accountName), handle: clean(value.handle, 100), avatarSeed: value.accountId} : null;

export function createPersonalServiceAdapter({views, policy = sourcePolicy, accounts = {}, presentation = {}, library = {}} = {}) {
  if (!views || !identity(views.generation) || !identity(views.windowId) || typeof views.create !== 'function') throw Error('Personal view owner unavailable');
  const generation = views.generation, windowId = views.windowId;
  const entries = new Map(), openings = new Map(), actions = new Set(), disposals = new Set(), inflight = new Set(), catalog = createPersonalCatalog();
  let active = 'chat', sequence = 0, accountGeneration = 0, closed = false, quiescing = false, unknown = false;
  let visible = false, occluded = false, bounds = null, compact = true, notice = null, noticeDestination = null, profile = null;
  let appearance = {theme: 'dark', textSize: 'medium', font: 'system', reducedMotion: false};
  let metaRows = [], metaSourceRows = [], metaStatus = 'idle', metaSelected = null, metaApps = {status: 'idle', items: unknownMetaApps()}, schedules = null, closePromise;
  let pending = 0, selection = 0, scheduleOwner = null, pinWrites = Promise.resolve();
  const apply = presentation.apply ?? applyPersonalPresentation;
  const alive = entry => !closed && entry && !entry.closed && entry.view && !entry.view.contents.isDestroyed();
  const ticket = entry => ({id: entry.id, epoch: entry.epoch, accountGeneration});
  const valid = (entry, key) => alive(entry) && entry.id === key.id && entry.epoch === key.epoch && accountGeneration === key.accountGeneration;
  function publishAccountGeneration() {
    try {views.accountGenerationChanged?.({generation, accountGeneration});}
    catch {unknown = true; quiescing = true;}
  }
  function scopedContents(entry) {
    const key = ticket(entry), raw = entry.view.contents;
    if (entry.facade?.key.epoch === key.epoch && entry.facade.key.accountGeneration === key.accountGeneration) return entry.facade.contents;
    const contents = new Proxy(raw, {get(target, property) {
      if (property === 'isDestroyed') return () => !valid(entry, key);
      const value = Reflect.get(target, property);
      if (typeof value !== 'function') return value;
      if (['removeListener', 'off'].includes(property)) return value.bind(target);
      return (...args) => {
        if (!valid(entry, key) || quiescing) throw Error('Stale Personal document');
        // This binding is host-produced. The native owner compares it with the
        // actual current controller/epoch before dispatch and on completion.
        if (['runPersonalOperation', 'activatePersonalPoint'].includes(property)) return value.call(target, ...args, {generation, viewId: entry.id, navigationEpoch: key.epoch, accountGeneration: key.accountGeneration, origin: policy.personalOrigin(entry.url)});
        return value.apply(target, args);
      };
    }});
    entry.facade = {key, contents};
    return contents;
  }
  const source = () => {
    const entry = entries.get('chat');
    if (!alive(entry) || entry.authenticating || entry.loading) return null;
    const key = ticket(entry);
    return {contents: scopedContents(entry), valid: () => valid(entry, key)};
  };
  const accountSync = createPersonalAccountSync({
    ...accounts.timing, read: accounts.read ?? readMetaAccount, source,
    enabled: () => !closed && !quiescing && [...entries.values()].some(e => alive(e) && !e.authenticating),
    openDocument: async (url, signal) => {
      if (closed || quiescing || signal.aborted || !/^https:\/\/www\.meta\.ai\/(?:@[A-Za-z0-9_.]{1,100})?$/.test(url)) throw Error('Account document unavailable');
      const entry = await ensure(`profile-${++sequence}`, 'chat', 'metadata', url);
      return {contents: scopedContents(entry), close: () => {void dispose(entry);}};
    },
    onChange: value => {
      if (closed) return;
      const next = safeProfile(value);
      if (profile && profile.accountId !== next?.accountId) {accountGeneration++; catalog.reset(); metaRows = []; metaSourceRows = []; metaSelected = null; metaStatus = 'idle'; schedules = null; metaApps = {status: 'idle', items: unknownMetaApps()}; publishAccountGeneration();}
      profile = next;
    },
  });
  function invalidateAccounts(preserve = null) {
    accountGeneration++; profile = null; catalog.reset(); metaRows = []; metaSourceRows = []; metaSelected = null; metaStatus = 'idle';
    metaApps = {status: 'idle', items: unknownMetaApps()}; schedules = null;
    publishAccountGeneration();
    accountSync.invalidate();
    for (const entry of entries.values()) if (entry !== preserve && entry.id !== preserve?.opener?.viewId && entry.role === 'personal' && entry.key !== entry.destination) {
      if (active === entry.key) active = entry.destination;
      void dispose(entry);
    }
  }
  function callbacks(entry) {
    return {
      navigationStarting(url) {
        if (closed || quiescing || entry.closed) return null;
        const allowed = entry.role === 'account' ? policy.allowedPersonalAccountURL(url) || url === 'about:blank' && Boolean(entry.opener) : policy.allowedPersonalURL(url);
        if (!allowed) {notice = 'This destination needs your browser. Your current page is still available.'; noticeDestination = entry.destination === 'chat' ? 'chat' : 'bot'; return null;}
        if (scheduleOwner?.id === entry.id) {schedules = null; scheduleOwner = null;}
        const authenticating = policy.personalAuthenticating(url);
        if (entry.authenticating !== authenticating || entry.role === 'account') invalidateAccounts(entry);
        entry.authenticating = authenticating; entry.url = url; entry.epoch++; entry.loading = true; entry.error = null;
        entry.back = false; entry.forward = false;
        return ticket(entry);
      },
      navigationCompleted(key, result) {
        const current = key && !closed && !quiescing && !entry.closed && key.id === entry.id && key.epoch === entry.epoch && key.accountGeneration === accountGeneration;
        if (!current || entry.view && !alive(entry) || !entry.loading) return false;
        entry.loading = false; entry.error = result?.ok === true ? null : 'The service could not load. Retry or open it in your browser.';
        entry.back = !entry.error && result?.back === true; entry.forward = !entry.error && result?.forward === true;
        if (!entry.error && entry.role === 'personal' && entry.view) {accountSync.request(); void present(entry); void readPersonalAuth(scopedContents(entry)).then(auth => {if (valid(entry, key)) entry.auth = auth;});}
        return true;
      },
      // Only a trusted native owner invokes this for a loaded same-document
      // route transition. Reuse normal invalidation before publishing completion.
      sameDocumentChanged(url, result) {
        if (entry.loading || policy.personalOrigin(url) !== policy.personalOrigin(entry.url)) return null;
        const hooks = callbacks(entry), key = hooks.navigationStarting(url);
        return hooks.navigationCompleted(key, {ok: true, back: result?.back === true, forward: result?.forward === true}) ? key : null;
      },
      async popup(url) {
        if (!alive(entry) || quiescing || entry.role !== 'personal' || entry.key !== active || !policy.allowedPersonalPopupURL(url, entry.url)) {
          notice = 'This account step needs your browser.'; noticeDestination = entry.destination === 'chat' ? 'chat' : 'bot'; return false;
        }
        if ([...entries.values()].some(e => !e.closed && e.role === 'account')) {notice = 'Finish or close the existing account window first.'; noticeDestination = null; return false;}
        invalidateAccounts(entry);
        await ensure('account', entry.destination, 'account', url, {viewId: entry.id, navigationEpoch: entry.epoch, origin: policy.personalOrigin(entry.url)});
        return !closed;
      },
      permission() {return false;},
      download() {if (!closed) {notice = 'To download this file, open the official service in your browser.'; noticeDestination = entry.destination === 'chat' ? 'chat' : 'bot';} return false;},
      closed() {entry.closed = true; if (entry.role === 'account') invalidateAccounts();},
    };
  }
  async function ensure(key, destination, role = 'personal', url = policy.personalTarget(destination), opener = null) {
    if (closed || quiescing) throw Error('Personal owner closed');
    const old = entries.get(key);
    if (alive(old)) return old;
    if (openings.has(key)) return openings.get(key);
    if ([...entries.values()].filter(e => !e.closed).length >= 32) throw Error('Personal view capacity reached');
    const opening = (async () => {
      const entry = {key, id: `personal-${++sequence}`, destination, role, url, opener, epoch: 0, loading: false, authenticating: policy.personalAuthenticating(url), closed: false, back: false, forward: false, error: null};
      entries.set(key, entry);
      try {
        entry.view = await views.create({id: entry.id, destination, partition: PERSONAL_PARTITION, role, url, opener, callbacks: callbacks(entry)});
        if (!entry.view?.contents || typeof entry.view.close !== 'function') throw Error('Invalid Personal view');
        if (closed || quiescing) {await dispose(entry); throw Error('Personal owner closed');}
        if (role === 'personal') await present(entry);
        return entry;
      } catch (error) {entry.closed = true; if (entry.view) await dispose(entry); throw error;}
    })();
    openings.set(key, opening);
    try {return await opening;} finally {openings.delete(key);}
  }
  function dispose(entry) {
    if (entry.disposal) return entry.disposal;
    entry.closed = true;
    entry.disposal = (async () => {
      try {const result = await entry.view?.close(); if (result?.confirmed !== true || result?.unknown) unknown = true; return {confirmed: result?.confirmed === true && !result?.unknown};}
      catch {unknown = true; return {confirmed: false};}
      finally {if (entry.role === 'metadata') entries.delete(entry.key);}
    })();
    disposals.add(entry.disposal);
    void entry.disposal.finally(() => disposals.delete(entry.disposal));
    return entry.disposal;
  }
  async function present(entry) {
    if (!alive(entry)) return false;
    const key = ticket(entry);
    let result;
    try {result = await apply(scopedContents(entry), compact, appearance);} catch {result = false;}
    return valid(entry, key) && result === true;
  }
  async function layout() {
    for (const entry of entries.values()) if (alive(entry) && entry.role === 'personal') {
      await entry.view.layout?.({visible: visible && !occluded && entry.key === active, bounds});
    }
  }
  async function select(destination, key = destination, url = policy.personalTarget(destination)) {
    const selected = ++selection;
    const entry = await ensure(key, destination, 'personal', url);
    if (!alive(entry) || quiescing) throw Error('Personal owner closed');
    if (selected === selection) {active = key; await layout(); accountSync.request();}
    return entry;
  }
  async function refresh(entry) {
    const key = ticket(entry), section = sections[entry.destination];
    if (section) {
      const contents = scopedContents(entry);
      await (library.prepare ?? preparePersonalCollection)(contents, section);
      if (!valid(entry, key) || quiescing) return;
      const result = await (library.read ?? readPersonalCollection)(contents, section);
      if (valid(entry, key)) catalog.update(section, result, true);
    } else {
      const owner = profile?.accountId;
      if (!owner) {metaRows = []; metaStatus = 'signed-out'; return;}
      const reader = await ensure('meta-history-reader', 'chat');
      const readerKey = ticket(reader), contents = scopedContents(reader);
      const stillValid = () => valid(entry, key) && valid(reader, readerKey) && profile?.accountId === owner;
      const sameAccount = async () => {
        const account = await (accounts.read ?? readMetaAccount)(contents);
        return account?.status === 'ready' && typeof account.handle === 'string' && `meta:${createHash('sha256').update(account.handle.toLowerCase()).digest('hex')}` === owner;
      };
      metaStatus = 'loading';
      try {
        const ready = await runMetaAction(contents, 'search');
        const raw = ready && stillValid() && await sameAccount() ? await readMetaChatRows(contents) : null;
        if (!stillValid()) return;
        if (!Array.isArray(raw) || !await sameAccount()) {metaStatus = 'unavailable'; return;}
        const pins = await views.metaPinStore?.read(owner) ?? [];
        if (stillValid()) {metaSourceRows = normalizeMetaChatRows(raw, owner); metaRows = mergeMetaChatPins(metaSourceRows, normalizeMetaChatRows(pins, owner)); metaStatus = 'ready';}
      } finally {await dispose(reader); entries.delete(reader.key);}
    }
    if (valid(entry, key)) accountSync.request();
  }
  function currentSchedules(entry) {
    return !quiescing && scheduleOwner && valid(entry, scheduleOwner) && !entry.loading && scheduledDocument(scopedContents(entry)) ? schedules : null;
  }
  function newMuseConversation() {
    const url = 'https://muse.ai/thread/new';
    // Match Electron's retainedChat contract: actual URL or pending target,
    // never the slot name after a submitted conversation becomes a saved thread.
    const existing = [...entries.values()].find(entry => !entry.closed && entry.role === 'personal' && entry.destination === 'bot'
      && (entry.key.startsWith('muse-new-chat-') || entry.key.startsWith('muse-item-'))
      && (alive(entry) && (entry.view.contents.getURL() === url || entry.loading && entry.url === url)
        || !entry.view && openings.has(entry.key) && entry.url === url));
    return select('bot', existing?.key ?? `muse-new-chat-${++sequence}`, url);
  }
  function snapshot() {
    const current = entries.get(active);
    const destination = current?.destination ?? 'chat';
    return structuredClone({generation, windowId, destination, service: policy.personalService(destination),
      viewId: current?.id ?? null, navigationEpoch: current?.epoch ?? 0, accountGeneration,
      loading: current?.loading ?? false, error: current?.error ?? null, notice, noticeCanOpenBrowser: Boolean(notice && noticeDestination), noticeBrowserDestination: noticeDestination,
      canGoBack: current?.back ?? false, canGoForward: current?.forward ?? false,
      visible: visible && !occluded && !closed, compact, appearance, profile,
      authenticating: current?.authenticating ?? false, authWindowOpen: [...entries.values()].some(e => e.role === 'account' && !e.closed),
      available: policy.personalAvailability(), library: catalog.snapshot(),
      metaChats: {status: metaStatus, items: metaRows.map(({id, title, pinned, localPinned, providerPinned}) => ({id, title:title.toWellFormed(), pinned, localPinned, providerPinned})), selectedId: metaSelected}, metaApps, schedules: currentSchedules(current),
      views: [...entries.values()].filter(e => e.role === 'personal' && !e.closed).map(e => ({viewId: e.id, destination: e.destination, service: policy.personalService(e.destination), navigationEpoch: e.epoch, accountGeneration, loading: e.loading, error: e.error, canGoBack: e.back, canGoForward: e.forward})),
    });
  }
  async function execute(input, actionId) {
    if (input.type === 'dismissNotice') {notice = null; noticeDestination = null; return;}
    if (input.type === 'layout') {visible = input.visible; bounds = input.bounds ?? bounds; await layout(); return;}
    if (input.type === 'navigate') {await select(input.destination); return;}
    if (input.type === 'presentation' || input.type === 'appearance') {
      if (input.type === 'presentation') compact = input.compact; else appearance = input.appearance;
      for (const entry of entries.values()) if (entry.role === 'personal') await present(entry);
      return;
    }
    if (input.type === 'prewarm') {
      const destination = ['bot', 'ideas', 'goals'].includes(input.target) ? input.target : input.target.startsWith('meta-') ? 'chat' : 'bot';
      const tool = input.target.includes('-') && input.target !== 'meta-chat';
      const entry = await ensure(tool ? input.target : destination, destination);
      if (tool) {
        const action = input.target.slice(input.target.indexOf('-') + 1), contents = scopedContents(entry);
        if (destination === 'chat') await runMetaAction(contents, action);
        else await (presentation.action ?? runPersonalAction)(contents, action);
      }
      await layout(); return;
    }
    let entry;
    if (input.type === 'serviceAction') entry = await select('bot', ['search', 'feed', 'library'].includes(input.action) ? `muse-${input.action}` : 'bot');
    else if (input.type === 'metaAction') entry = await select('chat', input.action === 'newChat' ? 'chat' : `meta-${input.action}`);
    else if (['metaSettings', 'metaApps'].includes(input.type)) entry = await select('chat');
    else {entry = entries.get(active); if (!alive(entry)) entry = await ensure(entry?.destination ?? 'chat', entry?.destination ?? 'chat');}
    const key = ticket(entry), contents = scopedContents(entry);
    let result = true;
    switch (input.type) {
      case 'back': case 'forward': case 'reload':
        if (input.type === 'back' && !entry.back || input.type === 'forward' && !entry.forward) return;
        if (typeof entry.view.history !== 'function') result = false; else await entry.view.history(input.type); break;
      case 'openExternal':
        result = await views.openExternal?.(policy.personalTarget(entry.destination)); break;
      case 'openNoticeExternal':
        if (notice && noticeDestination) result = await views.openExternal?.(policy.personalTarget(noticeDestination)); break;
      case 'refreshLibrary': await refresh(entry); break;
      case 'selectItem': {
        const item = catalog.get(input.id); if (!item) {result = false; break;}
        const direct = item.section === 'chats' && item.target.type === 'link';
        const target = direct ? await select('bot', `muse-item-${item.id}`, `https://muse.ai${item.target.value}`) : await select(destinations[item.section]);
        const targetKey = ticket(target);
        result = direct || await (library.activate ?? activatePersonalItem)(scopedContents(target), item.section, item);
        if (valid(target, targetKey) && result) catalog.select(item.id); break;
      }
      case 'newMuseChat': {await newMuseConversation(); break;}
      case 'serviceAction': result = await (presentation.action ?? runPersonalAction)(contents, input.action); break;
      case 'metaAction': {
        result = await runMetaAction(contents, input.action);
        if (input.action === 'scheduled' && valid(entry, key)) {const rows = await readMetaSchedules(contents); if (valid(entry, key)) {schedules = rows; scheduleOwner = key;}}
        break;
      }
      case 'metaSettings': result = await runMetaSettings(contents, input.section); break;
      case 'metaApps': {
        result = await runMetaSettings(contents, 'apps');
        if (!valid(entry, key) || !result) break;
        if (input.action === 'refresh') {const value = await readMetaApps(contents); if (valid(entry, key)) metaApps = value;}
        else {result = await connectMetaApp(contents, input.appId); if (valid(entry, key)) metaApps = {status: 'idle', items: unknownMetaApps()};} break;
      }
      case 'metaChats': {
        if (input.action === 'refresh') {await refresh(entry); break;}
        const row = metaRows.find(row => row.id === input.id);
        const owner = profile?.accountId;
        if (!row || !owner) {result = false; break;}
        // Persistence uses the existing account-scoped source store, never a
        // renderer-provided account key, path or new competing pin database.
        if (input.action === 'pin') {
          if (!views.metaPinStore) {result = false; break;}
          const job = pinWrites.catch(() => {}).then(async () => {
            if (!valid(entry, key) || profile?.accountId !== owner) return;
            const oldPins = await views.metaPinStore.read(owner);
            if (!valid(entry, key) || profile?.accountId !== owner) return;
            const next = oldPins.filter(item => item.id !== row.id); if (input.pinned) next.push(row);
            await views.metaPinStore.write(owner, next, {review:oldPins,row,pinned:input.pinned,actionId});
            if (valid(entry, key) && profile?.accountId === owner) metaRows = mergeMetaChatPins(metaSourceRows, next);
          });
          pinWrites = job; await job;
        } else {
          const target = await select('chat', `meta-item-${row.id}`), targetKey = ticket(target);
          if (!target.historyOpened) {
            const content = scopedContents(target);
            result = await runMetaAction(content, 'search') && valid(target, targetKey) && await openMetaChatRow(content, row);
            if (valid(target, targetKey) && result) target.historyOpened = true;
          }
          if (valid(target, targetKey) && result) metaSelected = row.id;
        }
        break;
      }
      case 'scheduleAction': {
        const current = currentSchedules(entry);
        if (!current) {result = false; break;}
        const item = input.action === 'new' ? {} : current.items.find(item => item.id === input.id);
        result = await activateMetaSchedule(contents, item, input.action); break;
      }
      default: throw Error('Unsupported Personal operation');
    }
    if (valid(entry, key) && !result) {notice = 'This control is unavailable on the current service page.'; noticeDestination = null;}
  }
  async function command(context, input) {
    const value = sourcePolicy.validatePersonalCommand(input);
    if (closed || quiescing || !context || Object.keys(context).some(k => !['generation', 'windowId', 'actionId'].includes(k)) || context.generation !== generation || context.windowId !== windowId || !identity(context.actionId) || actions.has(context.actionId) || actions.size >= 4096) throw Error('Invalid Personal native action');
    actions.add(context.actionId); pending++;
    const operation = execute(value,context.actionId); inflight.add(operation);
    try {await operation; return snapshot();} finally {pending--; inflight.delete(operation);}
  }
  async function phase(name) {
    quiescing = true; accountSync.close();
    await Promise.allSettled([...openings.values()]);
    await Promise.allSettled([...inflight]);
    const receipts = await Promise.all([...entries.values()].filter(e => e.view && !e.closed).map(async entry => {
      try {return await entry.view[name]?.();} catch {return null;}
    }));
    if (name === 'flush') return {persisted: pending === 0 && receipts.every(r => r?.persisted === true && r?.dirty === false && !r?.unknown), dirty: pending !== 0 || receipts.some(r => r?.dirty !== false)};
    const confirmed = receipts.every(r => r?.confirmed === true && !r?.unknown);
    if (!confirmed) unknown = true;
    return {confirmed, unknown};
  }
  return {snapshot, command,
    async setOccluded(value) {if (typeof value !== 'boolean') throw Error('Invalid occlusion'); occluded = value; await layout();},
    status: () => ({persisted: pending === 0, dirty: false, busy: pending !== 0 || openings.size !== 0, unknown}),
    flush: () => phase('flush'), stop: () => phase('stop'),
    close() {
      if (!closePromise) {
        closed = true; quiescing = true; accountGeneration++; profile = null; catalog.reset(); accountSync.close();
        closePromise = (async () => {
          await Promise.allSettled([...openings.values()]);
          await Promise.allSettled([...inflight]);
          const receipts = await Promise.all([...entries.values()].filter(e => e.view).map(dispose));
          await Promise.allSettled([...disposals]);
          return {confirmed: !unknown && receipts.every(r => r.confirmed), unknown};
        })();
      }
      return closePromise;
    },
  };
}
