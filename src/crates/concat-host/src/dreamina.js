// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors
//
// What is read from Dreamina's page, and where to press on it. Put into the
// page by dreamina.rs. Nothing here presses "generate" but `send`, which
// looks at the price in the same breath.
(() => {
    const GEN = '[data-testid="dreamina.generator"]';
    const SUBMIT = '[data-testid="dreamina.generator.submit"]';
    const vis = e => { const r = e && e.getBoundingClientRect(); return !!r && r.width > 0 && r.height > 0 && getComputedStyle(e).visibility !== 'hidden'; };
    const all = (q, from = document) => [...from.querySelectorAll(q)].filter(vis);
    const norm = s => (s || '').replace(/[\u200b\ufeff]/g, '').replace(/\s+/g, ' ').trim();
    const gen = () => all(GEN).filter(e => e.dataset.interactive === 'true').pop();
    const bar = () => { const g = gen(); return g && all('[class*="toolbar-settings-content"]', g).pop(); };
    const parts = () => { const b = bar(); return b ? b.innerText.split('\n').map(norm).filter(Boolean) : []; };
    const button = () => { const g = gen(); return g && all(SUBMIT, g).pop(); };
    const unlimited = /unbegrenzt|unlimited/i;
    const paid = /Alle generieren|Credits verbraucht|Fortfahren\?|Generate all|Continue\?/;
    const queued = /Warteschlange|Wird generiert|Generierung abbrechen|In queue|Generating|Cancel generation/i;
    const failed = /fehlgeschlagen|verstößt|konnte nicht (generiert|erstellt)|generation failed|violat|couldn.t be generated/i;
    const toggle = () => { const g = gen(); return g && all('[role="switch"]', g).find(s => unlimited.test(s.ariaLabel || s.parentElement.innerText)); };
    // The price beside the button: the number, or null for "not understood",
    // which is not zero.
    const price = () => {
        const b = button(), a = b && b.closest('[class*="toolbar-actions"]');
        if (!a) return null;
        const c = all('[class*="actual-credits"]', a).pop();
        const m = c ? norm(c.innerText).match(/^(\d+)(\s*\/\s*\S+)?$/) : null;
        return m ? +m[1] : null;
    };
    const free = () => {
        const s = toggle(), g = gen();
        return price() === 0 && (s ? s.getAttribute('aria-checked') === 'true' : !!g && unlimited.test(g.innerText));
    };
    const editor = () => { const g = gen(); return g && all('div.ProseMirror', g).pop(); };
    const squash = s => norm(s).replace(/\s+/g, '');
    const at = e => {
        if (!e) return null;
        e.scrollIntoView({ block: 'nearest', inline: 'nearest' });
        const r = e.getBoundingClientRect();
        return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    };
    const items = () => {
        const g = gen();
        return g ? all('[class*="reference-item"]', g)
            .filter(i => !i.querySelector('[class*="reference-upload"]') && !/reference-upload/.test(i.className)) : [];
    };
    // A sound is a card with its name; a picture is the picture.
    const named = i => !!i.querySelector('[class*="reference-attachment"]');
    const removal = () => all('button, [role="button"], span, div').filter(e => !e.children.length || e.tagName === 'BUTTON')
        .find(e => /^(Alle Referenzen entfernen|Remove all references)$/.test(norm(e.innerText)));
    const search = () => all('input').find(i => /^(Modelle suchen|Search models)/.test(i.placeholder));
    const option = name => all('label').filter(l => norm(l.innerText).split(' ')[0] === name).pop();
    const cards = () => [...document.querySelectorAll('[class*="history-image-card"]')].map(c => {
        const i = c.querySelector('img');
        const m = i && i.src.match(/\/([0-9a-f]{20,})~/);
        return m && { id: m[1], card: c };
    }).filter(Boolean);
    const tab = names => all('div, span, button').filter(e => names.includes(norm(e.innerText))).pop();

    window.__tarvelo = {
        state(prompt) {
            const g = gen(), text = document.body.innerText;
            const e = editor();
            const counts = [...document.querySelectorAll(GEN + ' [role="tab"]')].map(t => norm(t.innerText)).join(' ');
            // Many files are listed on tabs that count them; a few are not.
            const n = (r, few) => { const m = counts.match(r); return m ? +m[1] : counts.includes('(') ? 0 : few; };
            const refs = document.querySelector(GEN + ' [data-content-generator-references]') || g;
            const credit = [...document.querySelectorAll('body *')].filter(e => {
                const r = e.getBoundingClientRect();
                return !e.children.length && r.width > 0 && r.top < 130 && r.left > innerWidth - 160
                    && /^[\d.,]{2,}$/.test(e.textContent.trim());
            }).pop();
            return {
                kind: g ? g.dataset.generatorType : '',
                parts: parts(),
                price: price(),
                free: free(),
                unlimited: toggle() ? toggle().getAttribute('aria-checked') === 'true' : null,
                balance: credit ? +credit.textContent.replace(/\D/g, '') : null,
                signedOut: !!all('button, a, div').find(e => !e.children.length && /^(Anmelden|Sign in|Log in|Einloggen)$/.test(norm(e.innerText))),
                images: n(/(?:Bilder|Images?)\s*\((\d+)\)/, items().filter(i => !named(i)).length),
                sounds: n(/(?:Audio)\s*\((\d+)\)/, items().filter(named).length),
                items: items().length,
                listed: !!removal(),
                names: all(GEN + ' [class*="reference-attachment"]').map(e => norm(e.innerText)).filter(Boolean),
                loading: !!refs && !!refs.querySelector('[aria-busy="true"]:not(button), [class*="loading"], [class*="progress"], .lv-spin'),
                prompt: !!e && prompt !== null && squash(e.innerText) === squash(prompt),
                available: !!button() && !button().disabled && button().dataset.generatorSubmitAvailable !== 'false',
                paid: paid.test(text),
                queued: queued.test(text),
                failed: (text.match(failed) || [''])[0],
                served: window.__tarveloServed || 0,
                url: location.href,
            };
        },
        spot(what, name) {
            const b = bar(), g = gen();
            switch (what) {
                case 'model': return at(b && b.querySelector('span[class*="control"]'));
                case 'model-name': {
                    let p = search();
                    for (let i = 0; p && i < 10 && p !== g; i++, p = p.parentElement) {
                        const e = [...p.querySelectorAll('*')].find(e => !e.children.length && norm(e.textContent) === name);
                        if (e) { e.scrollIntoView({ block: 'center' }); return at(e); }
                    }
                    return null;
                }
                case 'format': return at(b && all('button', b).find(e => /\d[PK]\b/.test(e.innerText)));
                case 'length': return at(b && all('button', b).find(e => /^\s*\d+s\s*$/.test(e.innerText)));
                case 'count': return at(b && all('button', b).find(e => /^\s*\d+\s+(Bild|Bilder|Images?)\s*$/.test(e.innerText)));
                case 'length-field': return at(all('input').filter(i => /^\d+-\d+/.test(i.placeholder)).pop());
                case 'option': return at(option(name));
                case 'upload': return at(g && all('[class*="reference-upload"]', g).pop());
                case 'references': return at(items().pop());
                case 'remove': return at(removal() || document.querySelector(GEN + ' [data-native-reference-action="remove"]'));
                case 'unlimited': return at(toggle());
                case 'editor': return at(editor());
                case 'videos': return at(tab(['Videos']));
                case 'images': return at(tab(['Bilder', 'Images']));
                case 'image-card': {
                    const c = cards().find(c => c.id === name);
                    return at(c && (c.card.querySelector('[role="button"]') || c.card));
                }
                case 'download': return at(all('button').find(e => /^(Herunterladen|Download)$/.test(norm(e.innerText))));
                case 'video-card': return at(document.querySelector(`[data-video-id="${CSS.escape(name)}"]`));
            }
            return null;
        },
        range() {
            const f = all('input').filter(i => /^\d+-\d+/.test(i.placeholder)).pop();
            const m = f && f.placeholder.match(/^(\d+)-(\d+)/);
            if (f) { f.focus(); f.select(); }
            return m ? [+m[1], +m[2]] : null;
        },
        // A file arrives in pieces, and all of them are then handed to the
        // site in place of the computer's own file dialog.
        file(name, type, piece, first) {
            const files = window.__tarveloFiles = window.__tarveloFiles || [];
            if (first) files.push({ name, type, pieces: [] });
            const b = atob(piece), u = new Uint8Array(b.length);
            for (let i = 0; i < b.length; i++) u[i] = b.charCodeAt(i);
            files[files.length - 1].pieces.push(u);
            return files.length;
        },
        offer() {
            const files = (window.__tarveloFiles || []).map(f => new File(f.pieces, f.name, { type: f.type }));
            window.__tarveloFiles = [];
            window.__tarveloServed = 0;
            window.showOpenFilePicker = async () => {
                window.__tarveloServed++;
                return files.map(f => ({
                    kind: 'file', name: f.name, getFile: async () => f,
                    queryPermission: async () => 'granted', requestPermission: async () => 'granted',
                    isSameEntry: async () => false,
                }));
            };
            return files.length;
        },
        write(text) {
            const e = editor();
            if (!e) return false;
            e.focus();
            document.execCommand('selectAll');
            document.execCommand('delete');
            // Pasted, not typed: Enter in this field can send.
            const d = new DataTransfer();
            d.setData('text/plain', text);
            e.dispatchEvent(new ClipboardEvent('paste', { clipboardData: d, bubbles: true, cancelable: true }));
            return true;
        },
        // The one place that sends. `most` is the most it may cost, by the
        // price on the page now; nothing is what a free one costs, and then
        // the site must say so too.
        send(most, times) {
            const b = button(), cost = price();
            if (!b || b.disabled || cost === null || paid.test(document.body.innerText)) return { sent: false, cost };
            if (cost * times > most || (most === 0 && !free())) return { sent: false, cost };
            b.click();
            return { sent: true, cost: cost * times };
        },
        videos() {
            return [...document.querySelectorAll('[data-video-id]')].map(e => {
                const v = e.querySelector('video'), m = e.innerText.match(/(\d+):(\d\d)/);
                return { id: e.dataset.videoId, source: v ? (v.currentSrc || v.src) : '', seconds: m ? +m[1] * 60 + +m[2] : null };
            });
        },
        images() { return cards().map(c => ({ id: c.id, source: '', seconds: null })); },
        // Hears which address the site's own download button asks for.
        overhear() {
            window.__tarveloHeard = '';
            if (!window.__tarveloFetch) {
                window.__tarveloFetch = window.fetch;
                window.fetch = function (what, ...rest) {
                    const url = typeof what === 'string' ? what : what && (what.url || String(what));
                    if (/aigc_resize:0:0/.test(url || '')) window.__tarveloHeard = url;
                    return window.__tarveloFetch.call(this, what, ...rest);
                };
            }
            return true;
        },
        heard() { return window.__tarveloHeard || ''; },
        // Whether what is open in the library was made from `prompt`: its
        // panel, the one with the download button, has the prompt in full.
        // 2 is every word of it, 1 its beginning, 0 another one's, and
        // null that no panel is open yet.
        whose(prompt) {
            let panel = all('button').find(e => /^(Herunterladen|Download)$/.test(norm(e.innerText)));
            const titled = /Eingabeaufforderung|Prompt/i;
            for (let i = 0; panel && i < 14 && !titled.test(panel.innerText); i++) panel = panel.parentElement;
            if (!panel || !titled.test(panel.innerText)) return null;
            const held = squash(panel.innerText);
            // A reference is shown as a picture, not as its name.
            const words = prompt.split(/@(?:Image|Audio|Video)\s*\d+/i).map(squash).filter(w => w.length > 11);
            if (!words.length) return held.includes(squash(prompt)) ? 2 : 0;
            if (words.every(w => held.includes(w))) return 2;
            const start = words.join('').slice(0, 400);
            return start.length === 400 && held.replace(/@(?:Image|Audio|Video)\d+/gi, '').includes(start) ? 1 : 0;
        },
    };
    return true;
})()
