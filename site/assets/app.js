(() => {
  'use strict';
  const d = document, root = d.documentElement;
  const $ = (id) => d.getElementById(id);
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const phone = matchMedia('(max-width: 719px)');

  /* ---------- download links: always the latest release ---------- */
  const REPO = 'Prism99-collab/Pixo';
  const DL = 'https://github.com/' + REPO + '/releases/download/';
  const KEY = 'pixo-latest';
  const okUrl = (u) => typeof u === 'string' && u.startsWith(DL);
  const okTag = (t) => typeof t === 'string' && /^v\d+\.\d+\.\d+$/.test(t);

  function applyRelease(r) {
    if (!r) return;
    if (okUrl(r.x64)) d.querySelectorAll('[data-dl="x64"]').forEach((a) => { a.href = r.x64; });
    if (okUrl(r.arm)) d.querySelectorAll('[data-dl="arm64"]').forEach((a) => { a.href = r.arm; });
    if (okTag(r.tag)) d.querySelectorAll('[data-version]').forEach((s) => { s.textContent = r.tag.slice(1); });
  }

  function pick(json) {
    const assets = json && Array.isArray(json.assets) ? json.assets : [];
    const find = (re) => {
      const a = assets.find((x) => x && typeof x.name === 'string' && re.test(x.name));
      return a && okUrl(a.browser_download_url) ? a.browser_download_url : null;
    };
    return {
      tag: okTag(json && json.tag_name) ? json.tag_name : null,
      x64: find(/^Pixo-Setup-[\d.]+-x64\.exe$/),
      arm: find(/^Pixo-Setup-[\d.]+-arm64\.exe$/),
    };
  }

  let cached = null;
  try { cached = JSON.parse(sessionStorage.getItem(KEY) || 'null'); } catch (e) { cached = null; }
  if (cached && typeof cached === 'object') applyRelease(cached);
  else if (window.fetch) {
    fetch('https://api.github.com/repos/' + REPO + '/releases/latest', { credentials: 'omit', referrerPolicy: 'no-referrer' })
      .then((r) => (r.ok ? r.json() : Promise.reject(r.status)))
      .then((json) => {
        const r = pick(json);
        applyRelease(r);
        try { sessionStorage.setItem(KEY, JSON.stringify(r)); } catch (e) { /* storage off: fine */ }
      })
      .catch(() => { /* keep the releases/latest links */ });
  }

  /* ---------- shared: is the hero on screen and the tab visible ---------- */
  const watch = (el, cb) => {
    if (!el || !('IntersectionObserver' in window)) { cb(true); return; }
    new IntersectionObserver((es) => cb(es[0].isIntersecting), { rootMargin: '80px' }).observe(el);
  };

  /* ---------- the hero notch ---------- */
  const notch = $('notch'), panel = $('panel'), pill = $('pill');
  if (notch) {
    let open = false, how = '', heroOn = true, playing = true;

    const setOpen = (v, by) => {
      if (phone.matches) v = true;
      open = v; how = v ? by : '';
      notch.classList.toggle('is-open', v);
      pill.setAttribute('aria-expanded', String(v));
      panel.inert = !v;
    };
    phone.addEventListener('change', () => setOpen(phone.matches, 'auto'));
    setOpen(false, 'auto');
    panel.addEventListener('click', () => { if (open) how = 'click'; }); // using it pins it open

    pill.addEventListener('click', () => { setOpen(true, 'click'); const t = notch.querySelector('[role=tab][aria-selected=true]'); if (t) t.focus({ preventScroll: true }); });
    $('p-close').addEventListener('click', () => { setOpen(false); pill.focus({ preventScroll: true }); });
    $('tray').addEventListener('click', () => setOpen(!open, 'click'));
    notch.addEventListener('mouseenter', () => { if (!open) setOpen(true, 'hover'); });
    $('edge').addEventListener('mouseenter', () => { if (!open) setOpen(true, 'hover'); });
    notch.addEventListener('mouseleave', () => {
      if (open && (how === 'hover' || how === 'auto') && !notch.contains(d.activeElement)) setOpen(false);
    });
    notch.addEventListener('focusout', (e) => {
      if (open && !notch.contains(e.relatedTarget) && how !== 'auto') setOpen(false);
    });
    notch.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && open && !phone.matches) { setOpen(false); pill.focus({ preventScroll: true }); }
    });
    d.addEventListener('click', (e) => { if (open && how === 'click' && !notch.contains(e.target) && e.target.id !== 'tray' && !e.target.closest('#tray')) setOpen(false); });

    /* pages */
    const tabs = [...notch.querySelectorAll('[role=tab]')];
    let cur = 0;
    const show = (i, focus) => {
      i = (i + tabs.length) % tabs.length;
      if (i === cur) return;
      const back = i < cur;
      tabs.forEach((t, k) => {
        const on = k === i;
        t.setAttribute('aria-selected', String(on));
        t.tabIndex = on ? 0 : -1;
        const p = $(t.getAttribute('aria-controls'));
        p.classList.toggle('from-left', !on && back);
        p.classList.toggle('is-on', on);
      });
      $('p-title').textContent = tabs[i].dataset.title;
      cur = i;
      if (focus) tabs[i].focus();
    };
    tabs.forEach((t, k) => t.addEventListener('click', () => show(k, false)));
    notch.querySelector('.dock').addEventListener('keydown', (e) => {
      const k = { ArrowRight: cur + 1, ArrowLeft: cur - 1, Home: 0, End: tabs.length - 1 }[e.key];
      if (k !== undefined) { e.preventDefault(); show(k, true); }
    });
    notch.addEventListener('keydown', (e) => {
      if ((e.key === 'ArrowRight' || e.key === 'ArrowLeft') && !e.target.closest('.dock')) {
        e.preventDefault(); show(cur + (e.key === 'ArrowRight' ? 1 : -1), false);
      }
    });

    /* music */
    const lines = [...$('lyrics').children];
    const len = 221; let at = 72, li = 0, half = 0;
    const fmt = (s) => Math.floor(s / 60) + ':' + String(s % 60).padStart(2, '0');
    const playBtn = $('m-play');
    const setPlay = (v) => {
      playing = v;
      notch.classList.toggle('is-playing', v);
      playBtn.setAttribute('aria-label', v ? 'Pause' : 'Play');
      playBtn.querySelector('use').setAttribute('href', v ? '#i-pause' : '#i-play');
    };
    setPlay(true);
    playBtn.addEventListener('click', () => setPlay(!playing));
    const setLine = (i) => {
      li = (i + lines.length) % lines.length;
      lines.forEach((l, k) => l.classList.toggle('is-now', k === li));
      $('lyrics').style.transform = 'translateY(' + (-18 * li) + 'px)';
    };
    const setAt = (s) => { at = (s + len) % len; $('m-at').textContent = fmt(at); $('m-fill').style.transform = 'scaleX(' + (at / len).toFixed(4) + ')'; };
    notch.querySelectorAll('[data-act]').forEach((b) => b.addEventListener('click', () => {
      setAt(b.dataset.act === 'next' ? at + 20 : at - 20); setLine(li + (b.dataset.act === 'next' ? 1 : -1));
    }));

    /* focus timer */
    const FULL = 25 * 60, C = 289.03;
    let left = FULL, running = false;
    const ring = $('t-ring'), go = $('t-go'), note = $('t-note');
    const drawTimer = () => { $('t-left').textContent = fmt(left).padStart(5, '0'); ring.style.strokeDashoffset = String(C * (1 - left / FULL)); };
    go.addEventListener('click', () => {
      running = !running;
      go.setAttribute('aria-pressed', String(running));
      go.textContent = running ? 'Pause focus' : (left < FULL ? 'Resume' : 'Start focus');
    });
    let flashT = 0;
    const flash = (msg) => { note.textContent = msg; clearTimeout(flashT); flashT = setTimeout(() => { note.textContent = 'Lengths are yours to set'; }, 2200); };
    notch.querySelectorAll('[data-flash]').forEach((b) => b.addEventListener('click', () => flash(b.dataset.flash)));
    const awake = $('t-awake');
    awake.addEventListener('click', () => {
      const on = awake.getAttribute('aria-pressed') !== 'true';
      awake.setAttribute('aria-pressed', String(on));
      flash(on ? 'The PC stays awake' : 'Sleep as usual');
    });

    /* toolbox */
    const drop = $('drop');
    let dropBusy = false;
    drop.addEventListener('click', () => {
      if (dropBusy) return;
      dropBusy = true;
      const fill = $('drop-fill'), res = $('drop-res');
      res.textContent = 'Shrinking a copy';
      fill.style.transform = 'scaleX(0)';
      drop.classList.add('is-busy');
      requestAnimationFrame(() => requestAnimationFrame(() => { fill.style.transform = 'scaleX(1)'; }));
      setTimeout(() => { res.textContent = 'Copy saved, 610 KB'; }, reduce ? 0 : 1250);
      setTimeout(() => { drop.classList.remove('is-busy'); dropBusy = false; }, 4200);
    });

    /* calls */
    const toggle = (id, icons, labels) => {
      const b = $(id);
      b.addEventListener('click', () => {
        const on = b.getAttribute('aria-pressed') !== 'true';
        b.setAttribute('aria-pressed', String(on));
        if (icons) b.querySelector('use').setAttribute('href', on ? icons[1] : icons[0]);
        if (labels) b.querySelector('span').textContent = on ? labels[1] : labels[0];
      });
    };
    toggle('c-mute', ['#i-mic', '#i-mic-off'], ['Mute', 'Muted']);
    toggle('c-cam', ['#i-video-off', '#i-video'], ['Camera', 'Camera on']);
    toggle('c-share', null, ['Share', 'Sharing']);
    let callS = 724, inCall = true;
    const leave = $('c-leave'), calls = notch.querySelector('.calls');
    leave.addEventListener('click', () => {
      inCall = !inCall;
      calls.classList.toggle('is-left', !inCall);
      leave.querySelector('span').textContent = inCall ? 'Leave' : 'Rejoin';
      leave.querySelector('use').setAttribute('href', inCall ? '#i-leave' : '#i-phone');
      $('c-state').textContent = inCall ? '3 people' : 'You left the call';
      if (inCall) callS = 0;
    });

    /* one clock for the whole notch, paused off screen and in hidden tabs */
    const live = () => heroOn && !d.hidden;
    const syncPause = () => notch.closest('.scene').classList.toggle('paused', !live());
    watch($('scene'), (v) => { heroOn = v; syncPause(); });
    d.addEventListener('visibilitychange', syncPause);
    setInterval(() => {
      if (!live()) return;
      half = (half + 1) % 2;
      if (!half) {
        if (playing) setAt(at + 1);
        if (running && left > 0) { left -= 1; drawTimer(); if (!left) { running = false; go.textContent = 'Start focus'; go.setAttribute('aria-pressed', 'false'); left = FULL; flash('Focus done. Take five'); drawTimer(); } }
        if (inCall) { callS += 1; $('c-time').textContent = fmt(callS).padStart(5, '0'); }
      }
      if (playing && !reduce && open && cur === 0 && at % 3 === 0 && !half) setLine(li + 1);
    }, 500);

    /* say hello once, unless motion is reduced */
    if (!reduce && !phone.matches) setTimeout(() => { if (!open) setOpen(true, 'auto'); }, 700);
  }

  /* ---------- settings demo: drives the hero notch ---------- */
  const names = { mono: 'Mono', original: 'Original', minimal: 'Minimal', neon: 'Neon', prism: 'Prism', crystal: 'Crystal', abyss: 'Abyss', dusk: 'Dusk', coffee: 'Coffee' };
  d.querySelectorAll('input[name="shape"]').forEach((i) => i.addEventListener('change', () => { root.dataset.shape = i.value; }));
  d.querySelectorAll('input[name="theme"]').forEach((i) => i.addEventListener('change', () => {
    if (!names[i.value]) return;
    root.dataset.theme = i.value; $('theme-name').textContent = names[i.value];
  }));
  d.querySelectorAll('input[name="unit"]').forEach((i) => i.addEventListener('change', () => {
    root.dataset.unit = i.value;
    d.querySelectorAll('[data-temp]').forEach((s) => {
      const c = Number(s.dataset.temp);
      s.textContent = (i.value === 'f' ? Math.round(c * 9 / 5 + 32) : c) + '°';
    });
  }));
  d.querySelectorAll('.switch').forEach((b) => b.addEventListener('click', () => {
    const on = b.getAttribute('aria-checked') !== 'true';
    b.setAttribute('aria-checked', String(on));
    if (b.dataset.set === 'face') root.dataset.face = on ? 'on' : 'off';
    if (b.dataset.set === 'share') {
      const n = $('share-note');
      n.classList.toggle('is-hidden', on);
      n.textContent = on ? 'Out of screen shares, still on your screen' : 'Visible in screen shares';
    }
  }));

  /* ---------- search card: types its own examples ---------- */
  const q = $('sb-q'), res = $('sb-res');
  if (q && res) {
    const rows = [...res.children];
    const texts = rows.map((r) => r.querySelector('code').textContent);
    let n = 0, ch = texts[0].length, on = false, t = 0;
    const step = () => {
      clearTimeout(t);
      if (!on || d.hidden) return;
      const full = texts[n];
      if (ch < full.length) { ch += 1; q.textContent = full.slice(0, ch); t = setTimeout(step, 55 + Math.random() * 60); return; }
      t = setTimeout(() => {
        n = (n + 1) % texts.length; ch = 0; q.textContent = '';
        rows.forEach((r, k) => r.classList.toggle('is-on', k === n));
        t = setTimeout(step, 300);
      }, 2400);
    };
    if (!reduce) {
      watch(q.closest('.card'), (v) => { on = v; if (v) step(); else clearTimeout(t); });
      d.addEventListener('visibilitychange', () => { if (!d.hidden && on) step(); });
    }
  }
})();
