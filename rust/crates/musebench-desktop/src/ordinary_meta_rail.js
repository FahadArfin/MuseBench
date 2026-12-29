function museRail(action, expected, argument) {
    "use strict";
    // Runs in a private execution world in the top-level provider document.
    // Never read the composer, cookies, storage, or message bodies.
    const restore = () => {
        clearTimeout(globalThis.museTimer);
        document.querySelectorAll('style[data-musebench-rail]').forEach(el => el.remove());
    };
    if (!["https://www.meta.ai", "https://meta.ai"].includes(location.origin) || action === "restore") {
        restore();
        return null;
    }
    const navs = document.querySelectorAll('nav[data-slot="sidebar"][aria-label="Sidebar"]');
    const nav = navs[0];
    const menu = nav?.querySelector('[data-testid="user-menu-button"]');
    const handle = menu?.querySelector(':scope > span:only-of-type:not(:has(*))')?.textContent.trim();
    const fail = () => { restore(); return null; };
    if (navs.length !== 1 || !handle || !/^[a-zA-Z0-9._]{1,100}$/.test(handle)
        || document.querySelector('input[type=password],form[action*="login"]')
        || (expected && expected !== handle)) return fail();
    const text = el => (el.textContent || el.getAttribute('aria-label') || '').trim().replace(/\s+/g, ' ');
    const path = el => {
        if (!el.matches('a[href]') || el.hasAttribute('download') || el.target && el.target !== '_self') return null;
        const u = new URL(el.href, location.href);
        return u.origin === location.origin && !u.username && !u.password && !u.search && !u.hash
            ? u.pathname.replace(/\/$/, '') || '/' : null;
    };
    const links = [...nav.querySelectorAll('a[href]')];
    const controls = [...nav.querySelectorAll('button,[role=button],a')].filter(el =>
        !el.closest('form,[aria-disabled=true],:disabled'));
    const search = controls.find(el => /^search(chats)?(ctrlk|⌘k)?$/i.test((el.getAttribute('aria-label') || text(el)).replace(/[\s+]/g,''))
        && (!el.hasAttribute('href') || ['','#'].includes(el.getAttribute('href'))));
    const fresh = linksForNew();
    function linksForNew() {
        const button = nav.querySelector('[data-testid="new-chat-button"]');
        const link = button?.closest('a[href]') || button?.querySelector('a[href]');
        return link && path(link) === '/' ? link : null;
    }
    if (!fresh || !search) return fail();
    const history = [];
    const routes = new Map();
    for (const el of links) {
        const p = path(el);
        if (!p) continue;
        routes.set(p, el);
        if (!/^\/(conversation|prompt|c)\/[a-zA-Z0-9_-]{1,200}$/.test(p)) continue;
        const name = text(el).slice(0, 180);
        if (!name || history.some(r => r.path === p)) continue;
        history.push({path:p,title:name,pinned:!!el.closest('[data-pinned=true],[aria-label="Pinned"]')});
        if (history.length >= 120) break;
    }
    // Do not replace a populated provider history with an empty native one.
    if (!history.length && (links.some(el => /\/(conversation|prompt|c)\//.test(el.href))
        || [...nav.querySelectorAll('h2,h3,[data-slot="sidebar-group-label"]')].some(el => /^history$/i.test(text(el))))) return fail();
    if (action === 'click') {
        const el = argument === 'search' ? search : argument === 'new' ? fresh : routes.get(argument);
        if (!el || el.closest('form,[aria-disabled=true],:disabled') || !nav.contains(el)) return fail();
        el.click();
        return true;
    }
    if (action !== 'read') return fail();
    const sheet = document.querySelector('style[data-musebench-rail]') || document.createElement('style');
    const lease = String(performance.now());
    sheet.dataset.musebenchRail = lease;
    sheet.textContent ||= 'nav[data-slot="sidebar"][aria-label="Sidebar"],[data-slot="sidebar-container"]:has(nav[data-slot="sidebar"]), [data-slot="sidebar"]:has(nav[data-slot="sidebar"]) > [data-slot="sidebar-gap"] {display:none!important}';
    if (!sheet.isConnected) document.head.append(sheet);
    if (getComputedStyle(nav).display !== 'none') return fail();
    clearTimeout(globalThis.museTimer);
    globalThis.museTimer = setTimeout(() => {
        if (sheet.dataset.musebenchRail === lease) sheet.remove();
    }, 5500);
    let photo = null;
    const image = menu.querySelector('img');
    if (image?.naturalWidth) {
        try {
            if (globalThis.museImage !== image.currentSrc) {
                const canvas = document.createElement('canvas');
                canvas.width = canvas.height = 64;
                canvas.getContext('2d').drawImage(image,0,0,64,64);
                globalThis.musePhoto = canvas.toDataURL();
                globalThis.museImage = image.currentSrc;
            }
            photo = globalThis.musePhoto;
        } catch {}
    }
    return {handle,history,photo,current:location.pathname,tools:['/create','/artifacts','/scheduled','/vibes'].filter(p=>routes.has(p))};
}
