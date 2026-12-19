/* OpenCapture Stream — control room behaviour (aligned SPA shell).
 * Vanilla JS, same-origin fetch only. No external requests, no frameworks.
 * All dynamic values are rendered with DOM nodes / textContent, never raw HTML strings.
 */
(() => {
  'use strict';

  const REFRESH_MS = 1500;
  const FETCH_TIMEOUT_MS = 4500;
  const DEMO_USERNAME = 'admin';
  const SESSION_KEY = 'ocstream.demo.session';
  const REMEMBER_KEY = 'ocstream.demo.remember';
  const ADMIN_USER_ID = '00000000-0000-4000-8000-00000000000a';
  const SIGNIN_HASH = '#/signin';
  const HOME_HASH = '#/live/sources';

  const ROUTES = {
    sources: '/live/sources',
    programs: '/live/programs',
    encoders: '/live/encoders',
    packages: '/live/packages',
    channels: '/live/channels',
    workers: '/live/workers',
    snmp: '/live/snmp',
  };
  const SCREEN_TITLES = {
    sources: 'Sources',
    programs: 'Programs',
    encoders: 'Encoders',
    packages: 'Packages',
    channels: 'Channels',
    workers: 'Workers',
    snmp: 'SNMP',
  };

  const STATE_CLASSES = {
    Waiting: 'waiting',
    Queued: 'queued',
    Recording: 'recording',
    Pending: 'pending',
    Complete: 'complete',
    Failed: 'failed',
  };
  const WORKER_KINDS = [
    ['program', 'Program'],
    ['encode', 'Encode'],
    ['preview', 'Preview'],
  ];
  const NEXT_ACTION = { Waiting: 'start', Recording: 'stop', Pending: 'complete' };

  const COMMANDS = [
    'GetLiveStreamVersion',
    'GetLiveSourceVersion',
    'Authenticate',
    'GetUser',
    'GetChannels',
    'SubscribeChannels',
    'GetChannel',
    'SyncAndGetChannel',
    'AddChannel',
    'UpdateChannel',
    'RemoveChannel',
    'DescribeChannel',
    'RequestChannelPreview',
    'GetSources',
    'AddSource',
    'UpdateSource',
    'RemoveSource',
    'GetPrograms',
    'AddProgram',
    'UpdateProgram',
    'RemoveProgram',
    'GetSchedules',
    'AddSchedule',
    'RemoveSchedule',
  ];
  const PRESET_DATA = {
    GetLiveStreamVersion: {},
    GetLiveSourceVersion: {},
    Authenticate: { Name: 'admin', Password: 'demo' },
    GetUser: {},
    GetChannels: {},
    SubscribeChannels: {},
    GetChannel: { value: 1 },
    SyncAndGetChannel: { value: 1 },
    AddChannel: { Name: 'Studio C', Source: 'sdi://3', Description: 'Created over the command protocol' },
    UpdateChannel: { value: 1, Description: 'Updated description', Program: 'News' },
    RemoveChannel: { value: 1 },
    DescribeChannel: { value: 1 },
    RequestChannelPreview: { value: 1 },
    GetSources: {},
    AddSource: { Name: 'Studio Cam', Kind: 'SDI', Url: 'sdi://1', Config: {} },
    UpdateSource: { value: 1, Name: 'Studio Cam A', Kind: 'NDI', Url: 'ndi://studio' },
    RemoveSource: { value: 1 },
    GetPrograms: {},
    AddProgram: { Name: 'News', Description: 'Evening bulletin', Renditions: ['1080p', '720p'] },
    UpdateProgram: { value: 1, Description: 'Late bulletin' },
    RemoveProgram: { value: 1 },
    GetSchedules: {},
    AddSchedule: { channel_id: 1, start_ms: 1700000000000, note: 'Opening show' },
    RemoveSchedule: { value: 1 },
  };

  const app = {
    version: '',
    service: '',
    identityLoaded: false,
    session: null,
    view: null,
    screen: null,
    channels: [],
    channelsLoaded: false,
    channelError: '',
    selectedChannel: null,
    channelActionMsg: null,
    busy: new Set(),
    workers: { workers: [], active: 0, total: 0 },
    workersLoaded: false,
    workersError: '',
    outputs: null,
    outputsLoaded: false,
    outputsError: '',
    outputsFormDirty: false,
    importedSecretPresent: false,
    snmp: null,
    snmpState: 'loading',
    snmpError: '',
    sources: [],
    sourcesLoaded: false,
    sourcesError: '',
    selectedSource: null,
    editingSource: null,
    programs: [],
    programsLoaded: false,
    programsError: '',
    selectedProgram: null,
    editingProgram: null,
    assets: [],
    assetsLoaded: false,
    assetsError: '',
    schedules: [],
    schedulesLoaded: false,
    schedulesError: '',
    selectedScheduleDate: '',
    settings: null,
    settingsLoaded: false,
    settingsError: '',
    settingsDraft: null,
    selectedEncoder: null,
    online: null,
    refreshing: false,
    pendingRefresh: false,
    sig: {
      channels: '',
      workers: '',
      outputs: '',
      snmp: '',
      sources: '',
      programs: '',
      assets: '',
      schedules: '',
      encoders: '',
    },
    lastUpdated: null,
    consoleTouched: false,
    calendarMonth: null,
    channelDialogMode: 'create',
    channelDialogId: null,
    lastFocus: null,
  };

  const $ = (id) => document.getElementById(id);

  /* ---------- tiny DOM helper (text nodes only) ---------- */

  function el(tag, attrs, ...children) {
    const node = document.createElement(tag);
    if (attrs) {
      for (const [key, value] of Object.entries(attrs)) {
        if (value === null || value === undefined || value === false) continue;
        if (key === 'class') node.className = value;
        else if (key === 'text') node.textContent = value;
        else if (key === 'dataset') Object.assign(node.dataset, value);
        else if (key.startsWith('on') && typeof value === 'function') node.addEventListener(key.slice(2), value);
        else if (value === true) node.setAttribute(key, '');
        else node.setAttribute(key, String(value));
      }
    }
    appendChildren(node, children);
    return node;
  }

  function appendChildren(node, children) {
    for (const child of children) {
      if (child === null || child === undefined || child === false) continue;
      if (Array.isArray(child)) appendChildren(node, child);
      else node.append(child instanceof Node ? child : document.createTextNode(String(child)));
    }
  }

  function capitalize(text) {
    return text ? text.charAt(0).toUpperCase() + text.slice(1) : '';
  }

  function display(value) {
    return typeof value === 'string' && value.trim() !== '' ? value : '—';
  }

  function errorMessage(reason) {
    if (!reason) return 'Unknown error';
    return reason.message || String(reason);
  }

  function formatTime(date) {
    try {
      return date.toLocaleTimeString([], { hour12: false });
    } catch (_) {
      return date.toISOString().slice(11, 19);
    }
  }

  /* ---------- same-origin JSON client ---------- */

  async function fetchJson(path, options = {}) {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), FETCH_TIMEOUT_MS);
    try {
      const response = await fetch(path, { cache: 'no-store', ...options, signal: controller.signal });
      const text = await response.text();
      let body = null;
      if (text) {
        try {
          body = JSON.parse(text);
        } catch (_) {
          body = null;
        }
      }
      if (!response.ok) {
        const detail = body && typeof body.error === 'string' ? body.error : `HTTP ${response.status}${response.statusText ? ' ' + response.statusText : ''}`;
        const err = new Error(detail);
        err.status = response.status;
        err.body = body;
        throw err;
      }
      if (body === null) {
        const err = new Error('response was not valid JSON');
        err.status = response.status;
        throw err;
      }
      return body;
    } catch (err) {
      if (err && err.name === 'AbortError') throw new Error(`request timed out after ${FETCH_TIMEOUT_MS} ms`);
      throw err;
    } finally {
      clearTimeout(timer);
    }
  }

  /* ---------- toasts ---------- */

  function toast(message, kind = 'info') {
    const region = $('toast-region');
    while (region.children.length >= 3) region.firstElementChild.remove();
    const node = el('div', { class: `toast toast-${kind}` },
      el('span', { class: 'toast-dot', 'aria-hidden': 'true' }),
      el('span', { text: message }));
    region.append(node);
    setTimeout(() => {
      node.classList.add('leaving');
      setTimeout(() => node.remove(), 230);
    }, 3800);
  }

  /* ---------- auth gate + hash routing ---------- */

  function loadSession() {
    try {
      const raw = sessionStorage.getItem(SESSION_KEY);
      if (!raw) return null;
      const parsed = JSON.parse(raw);
      if (parsed && parsed.username === DEMO_USERNAME) return parsed;
    } catch (_) {
      /* storage unavailable or corrupt: treat as signed out */
    }
    return null;
  }

  function currentHashPath() {
    return location.hash.replace(/^#/, '');
  }

  function applyRoute() {
    const path = currentHashPath();
    if (!app.session) {
      if (path !== '/signin') {
        location.replace(SIGNIN_HASH);
        return;
      }
      showSignIn();
      return;
    }
    if (!path || path === '/' || path === '/signin') {
      location.replace(HOME_HASH);
      return;
    }
    let screen = null;
    for (const [key, route] of Object.entries(ROUTES)) {
      if (route === path) screen = key;
    }
    if (!screen) {
      location.replace(HOME_HASH);
      return;
    }
    showScreen(screen);
  }

  function showSignIn() {
    const entering = app.view !== 'signin';
    app.view = 'signin';
    app.screen = null;
    closeMenus();
    for (const dialog of document.querySelectorAll('dialog.modal[open]')) dialog.close();
    if (!$('console-drawer').hidden) closeConsole();
    $('app-shell').hidden = true;
    $('view-signin').hidden = false;
    document.title = 'Sign In · OpenCapture Stream';
    $('signin-version').textContent = `v${app.version || '0.1.0'}`;
    if (entering) {
      $('signin-error').textContent = '';
      $('signin-password').value = '';
      $('signin-username').value = '';
      $('signin-remember').checked = false;
      try {
        const remembered = sessionStorage.getItem(REMEMBER_KEY);
        if (remembered) {
          $('signin-username').value = remembered;
          $('signin-remember').checked = true;
          $('signin-password').focus();
        } else {
          $('signin-username').focus();
        }
      } catch (_) {
        $('signin-username').focus();
      }
    }
  }

  function handleSignIn(event) {
    event.preventDefault();
    const usernameInput = $('signin-username');
    const passwordInput = $('signin-password');
    const error = $('signin-error');
    const username = usernameInput.value.trim();
    const password = passwordInput.value;
    if (username !== DEMO_USERNAME || !password) {
      error.textContent = 'Invalid credentials. Use the local demo account: admin with any non-empty password.';
      (username !== DEMO_USERNAME ? usernameInput : passwordInput).focus();
      return;
    }
    error.textContent = '';
    const remember = $('signin-remember').checked;
    app.session = { username, signedInAt: new Date().toISOString(), demo: true, remember };
    try {
      sessionStorage.setItem(SESSION_KEY, JSON.stringify(app.session));
      if (remember) sessionStorage.setItem(REMEMBER_KEY, username);
      else sessionStorage.removeItem(REMEMBER_KEY);
    } catch (_) {
      /* session stays in memory for this page load */
    }
    passwordInput.value = '';
    $('account-name').textContent = username;
    location.hash = HOME_HASH;
    applyRoute();
  }

  function signOut() {
    closeMenus();
    try {
      sessionStorage.removeItem(SESSION_KEY);
    } catch (_) {
      /* ignore */
    }
    app.session = null;
    app.selectedChannel = null;
    app.channelActionMsg = null;
    app.busy.clear();
    if (location.hash !== SIGNIN_HASH) location.replace(SIGNIN_HASH);
    showSignIn();
    toast('Signed out.', 'info');
  }

  function showScreen(screen) {
    closeMenus();
    const entering = app.view !== screen;
    app.view = screen;
    app.screen = screen;
    $('view-signin').hidden = true;
    $('app-shell').hidden = false;
    for (const link of document.querySelectorAll('.nav-link[data-route]')) {
      const active = link.dataset.route === screen;
      link.classList.toggle('is-active', active);
      if (active) link.setAttribute('aria-current', 'page');
      else link.removeAttribute('aria-current');
    }
    for (const section of document.querySelectorAll('[data-screen]')) {
      section.hidden = section.dataset.screen !== screen;
    }
    document.title = `${SCREEN_TITLES[screen] || 'OpenCapture Stream'} · OpenCapture Stream`;
    if (entering) window.scrollTo(0, 0);
    updateStaticInfo();
    if (entering && app.session) refreshAll();
  }

  /* ---------- menus / dialog helpers / drawer ---------- */

  function closeMenus() {
    for (const [buttonId, menuId] of [['account-button', 'account-menu'], ['overflow-button', 'overflow-menu']]) {
      const menu = $(menuId);
      const button = $(buttonId);
      if (menu) menu.hidden = true;
      if (button) button.setAttribute('aria-expanded', 'false');
    }
  }

  function toggleMenu(buttonId, menuId) {
    const menu = $(menuId);
    if (!menu) return;
    const willOpen = menu.hidden;
    closeMenus();
    if (willOpen) {
      menu.hidden = false;
      $(buttonId).setAttribute('aria-expanded', 'true');
    }
  }

  function openDialog(id) {
    const dialog = $(id);
    if (dialog && !dialog.open) dialog.showModal();
  }

  function closeDialog(id) {
    const dialog = $(id);
    if (dialog && dialog.open) dialog.close();
  }

  function openConsole() {
    closeMenus();
    if (!$('console-drawer').hidden) return;
    app.lastFocus = document.activeElement && typeof document.activeElement.focus === 'function' ? document.activeElement : null;
    $('console-drawer').hidden = false;
    $('console-backdrop').hidden = false;
    $('console-close').focus();
  }

  function closeConsole() {
    if ($('console-drawer').hidden) return;
    $('console-drawer').hidden = true;
    $('console-backdrop').hidden = true;
    const target = app.lastFocus;
    app.lastFocus = null;
    if (target && document.contains(target) && typeof target.focus === 'function') target.focus();
  }

  function wireTablist(tablist, tabSelector, activate) {
    if (!tablist) return;
    tablist.addEventListener('keydown', (event) => {
      const tabs = Array.from(tablist.querySelectorAll(tabSelector));
      const index = tabs.indexOf(document.activeElement);
      if (index < 0) return;
      let next = null;
      if (event.key === 'ArrowRight') next = (index + 1) % tabs.length;
      else if (event.key === 'ArrowLeft') next = (index - 1 + tabs.length) % tabs.length;
      else if (event.key === 'Home') next = 0;
      else if (event.key === 'End') next = tabs.length - 1;
      if (next === null) return;
      event.preventDefault();
      tabs[next].focus();
      activate(tabs[next]);
    });
  }

  /* ---------- identity + polling ---------- */

  async function loadIdentity() {
    if (app.identityLoaded) return;
    try {
      const [health, version] = await Promise.all([fetchJson('/health'), fetchJson('/api/version')]);
      if (health && typeof health.service === 'string') app.service = health.service;
      if (version && typeof version.version === 'string') app.version = version.version;
      app.identityLoaded = true;
      const label = `v${app.version || '0.0.0'}`;
      $('service-name').textContent = app.service || 'OpenCapture Stream Service';
      $('version-pill').textContent = label;
      $('signin-version').textContent = label;
      $('about-version').textContent = label;
      $('about-service').textContent = app.service || 'OpenCapture Stream Service';
      $('version-pill').title = `${(version && version.name) || 'OpenCapture Stream'} ${app.version || ''}`.trim();
      if (!app.consoleTouched) runConsole(false);
    } catch (_) {
      // Header keeps the static own-brand defaults; the next poll retries.
    }
  }

  async function refreshAll(manual = false) {
    if (!app.session) return;
    if (app.refreshing) {
      app.pendingRefresh = true;
      return;
    }
    app.refreshing = true;
    try {
      if (!app.identityLoaded) await loadIdentity();

      const [channelsRes, workersRes, outputsRes, snmpRes, sourcesRes, programsRes, assetsRes, schedulesRes, settingsRes] = await Promise.allSettled([
        fetchJson('/api/channels'),
        fetchJson('/api/workers'),
        fetchJson('/api/outputs/config'),
        fetchJson('/api/snmp'),
        fetchJson('/api/sources'),
        fetchJson('/api/programs'),
        fetchJson('/api/assets'),
        fetchJson('/api/schedules'),
        fetchJson('/api/settings'),
      ]);

      if (channelsRes.status === 'fulfilled' && channelsRes.value && Array.isArray(channelsRes.value.channels)) {
        app.channels = channelsRes.value.channels;
        app.channelsLoaded = true;
        app.channelError = '';
      } else {
        app.channelsLoaded = false;
        app.channelError = errorMessage(channelsRes.status === 'rejected' ? channelsRes.reason : null);
      }

      if (workersRes.status === 'fulfilled' && workersRes.value && Array.isArray(workersRes.value.workers)) {
        const value = workersRes.value;
        app.workers = {
          workers: value.workers,
          active: Number.isFinite(value.active) ? value.active : 0,
          total: Number.isFinite(value.total) ? value.total : value.workers.length,
        };
        app.workersLoaded = true;
        app.workersError = '';
      } else {
        app.workersLoaded = false;
        app.workersError = errorMessage(workersRes.status === 'rejected' ? workersRes.reason : null);
      }

      if (outputsRes.status === 'fulfilled' && outputsRes.value && outputsRes.value.outputs && typeof outputsRes.value.outputs === 'object') {
        app.outputs = outputsRes.value.outputs;
        app.outputsLoaded = true;
        app.outputsError = '';
      } else {
        app.outputsLoaded = false;
        app.outputsError = errorMessage(outputsRes.status === 'rejected' ? outputsRes.reason : null);
      }

      if (snmpRes.status === 'fulfilled' && snmpRes.value && typeof snmpRes.value === 'object') {
        app.snmp = snmpRes.value;
        app.snmpState = 'present';
        app.snmpError = '';
      } else if (snmpRes.status === 'rejected' && snmpRes.reason && snmpRes.reason.status === 404) {
        app.snmp = null;
        app.snmpState = 'absent';
        app.snmpError = '';
      } else {
        app.snmp = null;
        app.snmpState = 'error';
        app.snmpError = errorMessage(snmpRes.status === 'rejected' ? snmpRes.reason : null);
      }

      if (sourcesRes.status === 'fulfilled' && sourcesRes.value && Array.isArray(sourcesRes.value.sources)) {
        app.sources = sourcesRes.value.sources;
        app.sourcesLoaded = true;
        app.sourcesError = '';
      } else {
        app.sourcesLoaded = false;
        app.sourcesError = errorMessage(sourcesRes.status === 'rejected' ? sourcesRes.reason : null);
      }

      if (programsRes.status === 'fulfilled' && programsRes.value && Array.isArray(programsRes.value.programs)) {
        app.programs = programsRes.value.programs;
        app.programsLoaded = true;
        app.programsError = '';
      } else {
        app.programsLoaded = false;
        app.programsError = errorMessage(programsRes.status === 'rejected' ? programsRes.reason : null);
      }

      if (assetsRes.status === 'fulfilled' && assetsRes.value && Array.isArray(assetsRes.value.assets)) {
        app.assets = assetsRes.value.assets;
        app.assetsLoaded = true;
        app.assetsError = '';
      } else {
        app.assetsLoaded = false;
        app.assetsError = errorMessage(assetsRes.status === 'rejected' ? assetsRes.reason : null);
      }

      if (schedulesRes.status === 'fulfilled' && schedulesRes.value && Array.isArray(schedulesRes.value.schedules)) {
        app.schedules = schedulesRes.value.schedules;
        app.schedulesLoaded = true;
        app.schedulesError = '';
      } else {
        app.schedulesLoaded = false;
        app.schedulesError = errorMessage(schedulesRes.status === 'rejected' ? schedulesRes.reason : null);
      }

      if (settingsRes.status === 'fulfilled' && settingsRes.value && settingsRes.value.settings && typeof settingsRes.value.settings === 'object') {
        app.settings = settingsRes.value.settings;
        app.settingsLoaded = true;
        app.settingsError = '';
      } else {
        app.settingsLoaded = false;
        app.settingsError = errorMessage(settingsRes.status === 'rejected' ? settingsRes.reason : null);
      }

      const snmpAbsent = snmpRes.status === 'rejected' && snmpRes.reason && snmpRes.reason.status === 404;
      const reachable = channelsRes.status === 'fulfilled' || workersRes.status === 'fulfilled' || outputsRes.status === 'fulfilled' || sourcesRes.status === 'fulfilled' || programsRes.status === 'fulfilled' || assetsRes.status === 'fulfilled' || schedulesRes.status === 'fulfilled' || settingsRes.status === 'fulfilled' || snmpAbsent || snmpRes.status === 'fulfilled';
      app.online = reachable;
      if (reachable) app.lastUpdated = new Date();
      setConnection(reachable);
      renderAll();
      if (manual) toast(reachable ? 'Dashboard refreshed.' : 'Refresh failed — the service did not answer.', reachable ? 'ok' : 'error');
    } finally {
      app.refreshing = false;
      if (app.pendingRefresh) {
        app.pendingRefresh = false;
        if (app.session) refreshAll(false);
      }
    }
  }

  function setConnection(online) {
    const conn = $('conn');
    conn.classList.toggle('online', online);
    conn.classList.toggle('offline', !online);
    $('conn-label').textContent = online ? 'Connected' : 'Offline · retrying';
  }

  function renderAll() {
    updateHeader();
    renderChannels();
    renderEncoders();
    renderWorkers();
    renderOutputs();
    renderSnmp();
    renderSources();
    renderPrograms();
    renderAssets();
    renderSchedules();
    updateStaticInfo();
    $('last-updated').textContent = app.lastUpdated ? `Updated ${formatTime(app.lastUpdated)}` : 'Updated —';
  }

  function updateHeader() {
    const loaded = app.workersLoaded;
    const active = loaded ? app.workers.active : null;
    $('worker-count').textContent = active === null ? '—' : String(active);
    $('worker-total').textContent = loaded ? String(app.workers.total) : '—';
    const on = active !== null && active > 0;
    $('tally').classList.toggle('on', on);
    $('tally-label').textContent = on ? 'ON AIR' : 'IDLE';
    $('nav-worker-count').textContent = loaded ? String(active) : '–';
    $('nav-channel-count').textContent = app.channelsLoaded ? String(app.channels.length) : '–';
  }

  function updateStaticInfo() {
    const host = location.host || '127.0.0.1';
    $('about-endpoint').textContent = host;
    $('settings-current-endpoint').textContent = host;
    if (app.session) $('account-name').textContent = app.session.username;
    if (app.channelsLoaded) {
      const recording = app.channels.filter((channel) => channel && channel.state === 'Recording').length;
      $('about-channels').textContent = `${app.channels.length} ${app.channels.length === 1 ? 'channel' : 'channels'} (${recording} recording)`;
    } else {
      $('about-channels').textContent = '—';
    }
    $('about-workers').textContent = app.workersLoaded ? `${app.workers.active} active / ${app.workers.total} total` : '—';
  }

  /* ---------- Channels ---------- */

  function findChannel(id) {
    return app.channels.find((channel) => channel && channel.id === id) || null;
  }

  function stateClass(state) {
    return STATE_CLASSES[state] || 'waiting';
  }

  function chipNodes(workers) {
    const flags = workers && typeof workers === 'object' ? workers : {};
    return WORKER_KINDS.map(([key, label]) => {
      const on = Boolean(flags[key]);
      return el('span', { class: `chip ${on ? 'on' : 'off'}`, title: `${label} worker ${on ? 'running' : 'stopped'}` },
        el('i', { 'aria-hidden': 'true' }), label, ' ', el('b', { text: on ? 'on' : 'off' }));
    });
  }

  function channelListItem(channel) {
    const state = typeof channel.state === 'string' ? channel.state : 'Unknown';
    const selected = channel.id === app.selectedChannel;
    return el('li', {},
      el('button', {
        type: 'button',
        class: `entity-item channel-item${selected ? ' is-selected' : ''}`,
        'data-channel-id': String(channel.id),
        'aria-pressed': selected ? 'true' : 'false',
        title: `View channel #${channel.id}`,
      },
        el('span', { class: 'entity-row' },
          el('span', { class: 'chan-id', text: `#${channel.id}` }),
          el('span', { class: 'entity-name', text: String(channel.name ?? '') }),
          el('span', { class: `badge badge-${stateClass(state)}`, text: state })),
        el('span', { class: 'entity-sub', text: String(channel.source ?? '') }),
        el('span', { class: 'chips' }, ...chipNodes(channel.workers))));
  }

  function renderChannelDetail(channel) {
    const state = typeof channel.state === 'string' ? channel.state : 'Unknown';
    const busy = app.busy.has(channel.id);
    $('detail-name').textContent = String(channel.name ?? '');
    $('detail-id').textContent = `#${channel.id}`;
    $('detail-source').textContent = String(channel.source ?? '');
    const badge = $('detail-state');
    badge.className = `badge badge-${stateClass(state)}`;
    badge.textContent = state;
    $('detail-chips').replaceChildren(...chipNodes(channel.workers));

    const next = NEXT_ACTION[state];
    for (const action of ['start', 'stop', 'complete']) {
      const button = $(`action-${action}`);
      const allowed = next === action;
      button.disabled = busy || !allowed;
      button.title = allowed ? `${capitalize(action)} channel #${channel.id}` : `${capitalize(action)} is not available from ${state}`;
    }
    $('detail-edit').disabled = false;
    $('detail-schedule').disabled = false;

    const msg = $('channel-action-msg');
    const current = app.channelActionMsg;
    if (current && current.id === channel.id && current.text) {
      msg.textContent = current.text;
      msg.className = `form-msg action-msg ${current.kind || ''}`;
    } else {
      msg.textContent = '';
      msg.className = 'form-msg action-msg';
    }
    renderChannelProgramPanel(channel);
  }

  function renderChannelProgramPanel(channel) {
    const kv = $('channel-program-kv');
    if (!kv) return;
    const rows = [
      ['Description', display(channel.description)],
      ['Program', display(channel.program)],
      ['Video Stream', display(channel.video_stream)],
      ['Audio Stream', display(channel.audio_stream)],
      ['Captioning', channel.captioning ? 'enabled' : 'disabled'],
      ['Package', display(channel.package)],
      ['Outputs', display(channel.outputs)],
    ];
    const frag = [];
    for (const [term, value] of rows) {
      frag.push(el('dt', { text: term }), el('dd', {}, el('span', { text: value })));
    }
    kv.replaceChildren(...frag);
  }

  function showChannelEmpty(title, text, withCreateButton) {
    $('channel-detail').hidden = true;
    const empty = $('channel-detail-empty');
    empty.hidden = false;
    const children = [el('strong', { text: title }), text];
    if (withCreateButton) {
      children.push(el('div', { class: 'empty-actions' },
        el('button', { type: 'button', class: 'btn btn-primary btn-sm', onclick: () => openChannelDialog('create') }, 'Configure Channel')));
    }
    empty.replaceChildren(...children);
  }

  function renderChannels(force = false) {
    if (app.channelsLoaded) {
      if (app.channels.length === 0) app.selectedChannel = null;
      else if (app.selectedChannel === null || !findChannel(app.selectedChannel)) app.selectedChannel = app.channels[0].id;
    }
    const busySig = Array.from(app.busy).sort().join(',');
    const sig = JSON.stringify({
      loaded: app.channelsLoaded,
      error: app.channelError,
      selected: app.selectedChannel,
      busy: busySig,
      msg: app.channelActionMsg,
      channels: app.channels,
    });
    if (!force && sig === app.sig.channels) return;
    app.sig.channels = sig;

    $('channel-count').textContent = app.channelsLoaded ? `${app.channels.length} ${app.channels.length === 1 ? 'channel' : 'channels'}` : 'unavailable';
    $('nav-channel-count').textContent = app.channelsLoaded ? String(app.channels.length) : '–';

    const list = $('channel-list');
    const listEmpty = $('channel-list-empty');

    if (!app.channelsLoaded) {
      listEmpty.hidden = true;
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, `Channels unavailable — ${app.channelError || 'the service did not answer.'}`));
      showChannelEmpty('Channels unavailable', app.channelError || 'The service did not answer. Retrying every 1.5 s.', false);
      return;
    }
    if (app.channels.length === 0) {
      list.replaceChildren();
      listEmpty.hidden = false;
      showChannelEmpty('No channels yet', 'Use Configure Channel to create the first channel. Name, Source and optional metadata are stored through /api/channels.', true);
      return;
    }

    listEmpty.hidden = true;
    list.replaceChildren(...app.channels.map((channel) => channelListItem(channel)));
    const selected = findChannel(app.selectedChannel);
    if (!selected) {
      showChannelEmpty('No channel selected', 'Select a channel from the list or configure a new channel to begin.', true);
      return;
    }
    $('channel-detail-empty').hidden = true;
    $('channel-detail').hidden = false;
    renderChannelDetail(selected);
  }

  function selectChannel(id) {
    if (!Number.isInteger(id) || app.selectedChannel === id) return;
    app.selectedChannel = id;
    app.channelActionMsg = null;
    renderChannels(true);
  }

  async function channelAction(id, action) {
    if (!Number.isInteger(id) || app.busy.has(id)) return;
    const channel = findChannel(id);
    if (!channel) return;
    app.busy.add(id);
    app.channelActionMsg = { id, text: `${capitalize(action)} requested…`, kind: '' };
    renderChannels(true);
    try {
      const reply = await fetchJson(`/api/channels/${id}/${action}`, { method: 'POST' });
      const state = reply && reply.state ? reply.state : 'updated';
      app.channelActionMsg = { id, text: `Channel #${id}: ${action} → ${state}`, kind: 'ok' };
      toast(`Channel #${id}: ${action} → ${state}`, 'ok');
    } catch (err) {
      app.channelActionMsg = { id, text: `Channel #${id}: ${action} failed — ${err.message}`, kind: 'bad' };
      toast(`Channel #${id}: ${action} failed — ${err.message}`, 'error');
    } finally {
      app.busy.delete(id);
      await refreshAll();
    }
  }

  function selectChannelTab(name) {
    for (const tab of document.querySelectorAll('[data-channel-tab]')) {
      const active = tab.dataset.channelTab === name;
      tab.classList.toggle('is-active', active);
      tab.setAttribute('aria-selected', active ? 'true' : 'false');
      tab.tabIndex = active ? 0 : -1;
    }
    for (const panel of document.querySelectorAll('[data-channel-panel]')) {
      panel.hidden = panel.dataset.channelPanel !== name;
    }
  }

  function updateChannelDialogOutputs() {
    const note = $('channel-dialog-outputs-note');
    if (note) {
      if (app.outputsLoaded && app.outputs) {
        const o = app.outputs;
        note.textContent = `Output package (live from GET /api/outputs/config): mode ${display(o.mode)}, bucket ${display(o.bucket)}, endpoint ${display(o.endpoint)}.`;
      } else {
        note.textContent = 'Output package details are read from GET /api/outputs/config.';
      }
    }
    const kv = $('channel-package-kv');
    if (!kv) return;
    if (app.outputsLoaded && app.outputs) {
      const o = app.outputs;
      kv.replaceChildren(
        el('dt', { text: 'Mode' }),
        el('dd', {}, el('span', { class: `badge ${o.mode === 'deploy' ? 'badge-complete' : 'badge-queued'}`, text: display(o.mode) })),
        el('dt', { text: 'Bucket' }),
        el('dd', {}, el('code', { text: display(o.bucket) })),
        el('dt', { text: 'Endpoint' }),
        el('dd', {}, el('code', { text: display(o.endpoint) })),
        el('dt', { text: 'Secret key' }),
        el('dd', {}, el('span', { class: 'kv-ok', text: typeof o.secret_key === 'string' && o.secret_key ? 'configured (hidden)' : 'missing' })),
      );
    } else {
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, 'Output configuration unavailable.'));
    }
  }

  function populateProgramSelect(selectedValue) {
    const select = $('channel-dialog-program');
    if (!select) return;
    const options = [el('option', { value: '' }, 'None')];
    const names = new Set();
    for (const program of app.programs) {
      if (!program || typeof program.name !== 'string') continue;
      names.add(program.name);
      options.push(el('option', { value: program.name }, program.name));
    }
    if (selectedValue && !names.has(selectedValue)) {
      options.push(el('option', { value: selectedValue }, selectedValue));
    }
    select.replaceChildren(...options);
    select.value = selectedValue || '';
  }

  function openChannelDialog(mode, channel) {
    closeMenus();
    const editing = mode === 'edit' && channel;
    app.channelDialogMode = editing ? 'edit' : 'create';
    app.channelDialogId = editing ? channel.id : null;
    const name = $('channel-dialog-name');
    const source = $('channel-dialog-source');
    const description = $('channel-dialog-description');
    const video = $('channel-dialog-video');
    const audio = $('channel-dialog-audio');
    const captioning = $('channel-dialog-captioning');
    const pkg = $('channel-dialog-package');
    const outputs = $('channel-dialog-outputs');
    const save = $('channel-dialog-save');
    const note = $('channel-dialog-note');
    $('channel-dialog-msg').textContent = '';
    $('channel-dialog-msg').className = 'form-msg bad';
    if (editing) {
      name.value = String(channel.name ?? '');
      source.value = String(channel.source ?? '');
      description.value = String(channel.description ?? '');
      video.value = String(channel.video_stream ?? '');
      audio.value = String(channel.audio_stream ?? '');
      captioning.checked = Boolean(channel.captioning);
      pkg.value = String(channel.package ?? '');
      outputs.value = String(channel.outputs ?? '');
      note.textContent = `Edit channel #${channel.id}. Changes are saved with PUT /api/channels/${channel.id}.`;
    } else {
      name.value = '';
      source.value = '';
      description.value = '';
      video.value = '';
      audio.value = '';
      captioning.checked = false;
      pkg.value = app.outputsLoaded && app.outputs && typeof app.outputs.bucket === 'string' ? app.outputs.bucket : '';
      outputs.value = app.outputsLoaded && app.outputs && typeof app.outputs.endpoint === 'string' ? app.outputs.endpoint : '';
      note.textContent = 'Create a channel. Name and Source are required; optional metadata is stored through POST /api/channels.';
    }
    populateProgramSelect(editing ? String(channel.program ?? '') : '');
    name.disabled = false;
    source.disabled = false;
    save.disabled = false;
    updateChannelDialogOutputs();
    openDialog('dialog-channel');
    name.focus();
  }

  async function handleChannelDialogSubmit(event) {
    event.preventDefault();
    const nameInput = $('channel-dialog-name');
    const sourceInput = $('channel-dialog-source');
    const msg = $('channel-dialog-msg');
    const save = $('channel-dialog-save');
    const name = nameInput.value.trim();
    const source = sourceInput.value.trim();
    msg.textContent = '';
    if (!name || !source) {
      msg.textContent = !name && !source ? 'Name and source are both required.' : (!name ? 'Name is required.' : 'Source is required.');
      (name ? sourceInput : nameInput).focus();
      return;
    }
    const payload = {
      name,
      source,
      description: $('channel-dialog-description').value.trim(),
      program: $('channel-dialog-program').value,
      video_stream: $('channel-dialog-video').value.trim(),
      audio_stream: $('channel-dialog-audio').value.trim(),
      captioning: $('channel-dialog-captioning').checked,
      package: $('channel-dialog-package').value.trim(),
      outputs: $('channel-dialog-outputs').value.trim(),
    };
    const editing = app.channelDialogMode === 'edit' && Number.isInteger(app.channelDialogId);
    save.disabled = true;
    const label = save.textContent;
    save.textContent = 'Saving…';
    try {
      const reply = editing
        ? await fetchJson(`/api/channels/${app.channelDialogId}`, {
            method: 'PUT',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          })
        : await fetchJson('/api/channels', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          });
      const channel = reply && reply.channel ? reply.channel : null;
      const id = editing ? app.channelDialogId : (reply && Number.isInteger(reply.id) ? reply.id : null);
      if (Number.isInteger(id)) {
        app.selectedChannel = id;
        app.channelActionMsg = null;
      }
      closeDialog('dialog-channel');
      toast(editing ? `Channel #${id} updated.` : `Channel #${id} created in ${channel && channel.state ? channel.state : 'Waiting'}.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `${editing ? 'Update' : 'Create'} failed: ${err.message}`;
      toast(`${editing ? 'Update' : 'Create'} channel failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
      save.textContent = label;
    }
  }

  /* ---------- Sources ---------- */

  function configObject(value) {
    return value && typeof value === 'object' && !Array.isArray(value) ? value : {};
  }

  function sourceTrackList(source, key) {
    const config = configObject(source.config);
    const list = config[key];
    return Array.isArray(list) ? list.filter((item) => typeof item === 'string' && item.trim() !== '') : [];
  }

  function renderSources(force = false) {
    if (app.sourcesLoaded) {
      if (app.sources.length === 0) app.selectedSource = null;
      else if (app.selectedSource === null || !app.sources.some((source) => source && source.id === app.selectedSource)) {
        app.selectedSource = app.sources[0].id;
      }
    }
    const sig = JSON.stringify({
      loaded: app.sourcesLoaded,
      error: app.sourcesError,
      sources: app.sources,
      selected: app.selectedSource,
      editing: app.editingSource,
    });
    if (!force && sig === app.sig.sources) return;
    app.sig.sources = sig;

    const list = $('source-list');
    const empty = $('source-list-empty');
    const listWrapEmpty = !app.sourcesLoaded || app.sources.length === 0;
    if (!app.sourcesLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, `Sources unavailable — ${app.sourcesError || 'the service did not answer.'}`));
      empty.hidden = true;
    } else if (app.sources.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
    } else {
      empty.hidden = true;
      list.replaceChildren(...app.sources.map((source) => {
        const selected = source.id === app.selectedSource;
        return el('li', {},
          el('button', {
            type: 'button',
            class: `entity-item${selected ? ' is-selected' : ''}`,
            'data-source-id': String(source.id),
            'aria-pressed': selected ? 'true' : 'false',
            title: `View source #${source.id}`,
          },
            el('span', { class: 'entity-row' },
              el('span', { class: 'chan-id', text: `#${source.id}` }),
              el('span', { class: 'entity-name', text: String(source.name ?? '') }),
              el('span', { class: 'badge badge-queued', text: String(source.kind ?? '') })),
            el('span', { class: 'entity-sub', text: String(source.url || 'no URL') })));
      }));
    }
    const pill = $('sources-pill');
    if (pill) pill.textContent = !app.sourcesLoaded ? 'unavailable' : `Live · ${app.sources.length} source${app.sources.length === 1 ? '' : 's'}`;

    const selected = app.sources.find((source) => source && source.id === app.selectedSource) || null;
    $('source-detail-empty').hidden = Boolean(selected);
    $('source-detail').hidden = !selected;
    if (!selected) {
      if (app.sourcesLoaded && app.sources.length === 0) {
        $('source-detail-empty').replaceChildren(
          el('strong', { text: 'No sources yet' }),
          'Add a source with the Configure Source form on the left. Supported kinds: SDI, TS, RTMP, SRT, NDI, ST2110.',
        );
      } else {
        $('source-detail-empty').replaceChildren(
          el('strong', { text: 'No source selected' }),
          'Select a source from the list or add a new one.',
        );
      }
      return;
    }
    renderSourceDetail(selected);
    if (listWrapEmpty) {
      /* keep empty-state layout deterministic */
    }
  }

  function renderSourceDetail(source) {
    $('source-detail-name').textContent = String(source.name ?? '');
    const kind = String(source.kind ?? '');
    const url = String(source.url ?? '');
    $('source-detail-sub').textContent = `#${source.id} · ${kind} · ${url || 'no URL'}`;
    $('source-preview-text').textContent = `${kind}${url ? ' · ' + url : ''}`;
    $('source-preview-note').textContent = `Preview reflects source #${source.id} (${String(source.name ?? '')}); live media capture is not part of this build.`;

    const config = configObject(source.config);
    const audio = sourceTrackList(source, 'audio_tracks');
    const text = sourceTrackList(source, 'text_tracks');
    const configKeys = Object.keys(config);
    const stats = [
      ['ID', String(source.id)],
      ['Kind', kind],
      ['URL', url || '—'],
      ['Config keys', configKeys.length ? configKeys.join(', ') : 'none'],
      ['Audio tracks', String(audio.length)],
      ['Text tracks', String(text.length)],
    ];
    const frag = [];
    for (const [term, value] of stats) frag.push(el('dt', { text: term }), el('dd', {}, el('code', { text: value })));
    $('source-stats-kv').replaceChildren(...frag);

    const renderTracks = (listId, items, key) => {
      const list = $(listId);
      if (!items.length) {
        list.replaceChildren(el('li', { class: 'kv-muted', text: 'No tracks configured.' }));
        return;
      }
      list.replaceChildren(...items.map((label, index) => el('li', {},
        el('span', { text: label }),
        ' ',
        el('button', {
          class: 'btn btn-sm',
          type: 'button',
          title: `Remove ${key === 'audio_tracks' ? 'audio' : 'text'} track`,
          onclick: () => removeSourceTrack(key, index),
        }, 'Remove'))));
    };
    renderTracks('source-audio-list', audio, 'audio_tracks');
    renderTracks('source-text-list', text, 'text_tracks');
  }

  function selectSource(id) {
    if (!Number.isInteger(id) || app.selectedSource === id) return;
    app.selectedSource = id;
    renderSources(true);
  }

  function resetSourceForm() {
    app.editingSource = null;
    $('source-form-title').textContent = 'Configure Source';
    $('source-name').value = '';
    $('source-kind').value = 'SDI';
    $('source-url').value = '';
    $('source-config').value = '';
    $('source-save').textContent = 'Add Source';
    $('source-cancel').hidden = true;
    $('source-form-msg').textContent = '';
    $('source-form-msg').className = 'form-msg';
  }

  function startNewSource() {
    resetSourceForm();
    $('source-name').focus();
  }

  function startEditSource(source) {
    if (!source) return;
    app.editingSource = source.id;
    $('source-form-title').textContent = `Configure Source · Edit #${source.id}`;
    $('source-name').value = String(source.name ?? '');
    $('source-kind').value = String(source.kind ?? 'SDI');
    $('source-url').value = String(source.url ?? '');
    let configText = '{}';
    try {
      configText = JSON.stringify(source.config && typeof source.config === 'object' ? source.config : {}, null, 2);
    } catch (_) {
      configText = '{}';
    }
    $('source-config').value = configText;
    $('source-save').textContent = 'Save Source';
    $('source-cancel').hidden = false;
    $('source-form-msg').textContent = '';
    $('source-form-msg').className = 'form-msg';
    $('source-name').focus();
  }

  async function handleSourceSubmit(event) {
    event.preventDefault();
    const msg = $('source-form-msg');
    msg.className = 'form-msg';
    const name = $('source-name').value.trim();
    const kind = $('source-kind').value;
    const url = $('source-url').value.trim();
    const configText = $('source-config').value.trim();
    if (!name) {
      msg.textContent = 'Source name is required.';
      msg.className = 'form-msg bad';
      $('source-name').focus();
      return;
    }
    let config = {};
    if (configText) {
      try {
        config = JSON.parse(configText);
      } catch (err) {
        msg.textContent = `Config must be valid JSON: ${err.message}`;
        msg.className = 'form-msg bad';
        return;
      }
      if (!config || typeof config !== 'object' || Array.isArray(config)) {
        msg.textContent = 'Config must be a JSON object.';
        msg.className = 'form-msg bad';
        return;
      }
    }
    const editing = Number.isInteger(app.editingSource);
    const payload = { name, kind, url, config };
    const save = $('source-save');
    save.disabled = true;
    try {
      const reply = editing
        ? await fetchJson(`/api/sources/${app.editingSource}`, {
            method: 'PUT',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          })
        : await fetchJson('/api/sources', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          });
      const id = reply && reply.source ? reply.source.id : app.editingSource;
      if (Number.isInteger(id)) app.selectedSource = id;
      resetSourceForm();
      toast(editing ? `Source #${id} updated.` : `Source #${id} added.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Source save failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
    }
  }

  async function deleteSelectedSource() {
    const source = app.sources.find((item) => item && item.id === app.selectedSource);
    if (!source) return;
    try {
      await fetchJson(`/api/sources/${source.id}`, { method: 'DELETE' });
      if (app.editingSource === source.id) resetSourceForm();
      app.selectedSource = null;
      toast(`Source #${source.id} removed.`, 'ok');
      await refreshAll();
    } catch (err) {
      toast(`Remove source failed — ${err.message}`, 'error');
    }
  }

  async function updateSourceConfig(source, config) {
    await fetchJson(`/api/sources/${source.id}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ config }),
    });
    await refreshAll();
  }

  async function addSourceTrack(key) {
    const source = app.sources.find((item) => item && item.id === app.selectedSource);
    if (!source) return;
    const inputId = key === 'audio_tracks' ? 'source-audio-input' : 'source-text-input';
    const value = $(inputId).value.trim();
    if (!value) {
      toast('Enter a track label first.', 'error');
      return;
    }
    const config = cloneJson(configObject(source.config));
    const existing = Array.isArray(config[key]) ? config[key] : [];
    existing.push(value);
    config[key] = existing;
    try {
      await updateSourceConfig(source, config);
      $(inputId).value = '';
      toast(`Track “${value}” added to source #${source.id}.`, 'ok');
    } catch (err) {
      toast(`Add track failed — ${err.message}`, 'error');
    }
  }

  async function removeSourceTrack(key, index) {
    const source = app.sources.find((item) => item && item.id === app.selectedSource);
    if (!source) return;
    const config = cloneJson(configObject(source.config));
    if (!Array.isArray(config[key])) return;
    config[key].splice(index, 1);
    try {
      await updateSourceConfig(source, config);
      toast('Track removed.', 'ok');
    } catch (err) {
      toast(`Remove track failed — ${err.message}`, 'error');
    }
  }

  function showSourceStatistics() {
    const source = app.sources.find((item) => item && item.id === app.selectedSource);
    if (!source) return;
    const config = configObject(source.config);
    const keys = Object.keys(config);
    const audio = sourceTrackList(source, 'audio_tracks').length;
    const text = sourceTrackList(source, 'text_tracks').length;
    toast(`Source #${source.id} (${source.kind}): ${source.url || 'no URL'}, ${keys.length} config key(s), ${audio} audio track(s), ${text} text track(s).`, 'info');
  }

  /* ---------- Programs ---------- */

  function renditionLabel(rendition, index) {
    if (typeof rendition === 'string') return rendition;
    if (rendition && typeof rendition === 'object') {
      if (typeof rendition.name === 'string' && rendition.name.trim()) return rendition.name;
      return JSON.stringify(rendition);
    }
    return `Rendition ${index + 1}`;
  }

  function renderPrograms(force = false) {
    if (app.programsLoaded) {
      if (app.programs.length === 0) app.selectedProgram = null;
      else if (app.selectedProgram === null || !app.programs.some((program) => program && program.id === app.selectedProgram)) {
        app.selectedProgram = app.programs[0].id;
      }
    }
    const sig = JSON.stringify({
      loaded: app.programsLoaded,
      error: app.programsError,
      programs: app.programs,
      selected: app.selectedProgram,
      assets: app.assets,
      assetsLoaded: app.assetsLoaded,
    });
    if (!force && sig === app.sig.programs) return;
    app.sig.programs = sig;

    const list = $('program-list');
    const empty = $('program-list-empty');
    if (!app.programsLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, `Programs unavailable — ${app.programsError || 'the service did not answer.'}`));
      empty.hidden = true;
    } else if (app.programs.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
    } else {
      empty.hidden = true;
      list.replaceChildren(...app.programs.map((program) => {
        const selected = program.id === app.selectedProgram;
        const renditions = Array.isArray(program.renditions) ? program.renditions : [];
        return el('li', {},
          el('button', {
            type: 'button',
            class: `entity-item${selected ? ' is-selected' : ''}`,
            'data-program-id': String(program.id),
            'aria-pressed': selected ? 'true' : 'false',
            title: `View program #${program.id}`,
          },
            el('span', { class: 'entity-row' },
              el('span', { class: 'chan-id', text: `#${program.id}` }),
              el('span', { class: 'entity-name', text: String(program.name ?? '') }),
              el('span', { class: 'entity-meta', text: `${renditions.length} rendition${renditions.length === 1 ? '' : 's'}` })),
            el('span', { class: 'entity-sub', text: String(program.description || 'no description') })));
      }));
    }
    const pill = $('programs-pill');
    if (pill) pill.textContent = !app.programsLoaded ? 'unavailable' : `Live · ${app.programs.length} program${app.programs.length === 1 ? '' : 's'}`;

    const program = app.programs.find((item) => item && item.id === app.selectedProgram) || null;
    $('program-detail-empty').hidden = Boolean(program);
    $('program-detail').hidden = !program;
    if (!program) {
      if (app.programsLoaded && app.programs.length === 0) {
        $('program-detail-empty').replaceChildren(
          el('strong', { text: 'No programs yet' }),
          'Add a program with the Configure Program form on the left. Renditions are stored as an array through /api/programs.',
        );
      } else {
        $('program-detail-empty').replaceChildren(
          el('strong', { text: 'No program selected' }),
          'Select a program from the list or add a new one.',
        );
      }
      return;
    }
    renderProgramDetail(program);
  }

  function renderProgramDetail(program) {
    const renditions = Array.isArray(program.renditions) ? program.renditions : [];
    $('program-detail-name').textContent = String(program.name ?? '');
    $('program-detail-sub').textContent = `#${program.id} · ${renditions.length} rendition${renditions.length === 1 ? '' : 's'}`;
    $('program-description-view').textContent = program.description ? String(program.description) : 'No description configured.';

    const treeItems = renditions.length
      ? el('ol', {}, ...renditions.map((rendition, index) => el('li', {},
          `Rendition: ${renditionLabel(rendition, index)}`,
          el('ol', {},
            el('li', {}, 'Segment: primary'),
            el('li', {}, 'Material: program output')))))
      : el('li', { class: 'kv-muted', text: 'No renditions configured.' });
    const structure = el('ol', { class: 'tree-list' },
      el('li', {}, `Program: ${String(program.name ?? '')}`, treeItems));
    $('program-structure').replaceChildren(structure);

    const materials = $('program-materials-list');
    if (!app.assetsLoaded) {
      materials.replaceChildren(el('li', { class: 'kv-muted', text: 'Asset library unavailable.' }));
    } else if (app.assets.length === 0) {
      materials.replaceChildren(el('li', { class: 'kv-muted', text: 'No uploaded assets yet. Use Browse to upload one.' }));
    } else {
      materials.replaceChildren(...app.assets.map((asset) => el('li', {},
        el('span', { text: asset.name }),
        ' ',
        el('span', { class: 'kv-muted', text: `(${Number(asset.size) || 0} bytes)` }))));
    }
  }

  function selectProgram(id) {
    if (!Number.isInteger(id) || app.selectedProgram === id) return;
    app.selectedProgram = id;
    renderPrograms(true);
  }

  function resetProgramForm() {
    app.editingProgram = null;
    $('program-form-title').textContent = 'Configure Program';
    $('program-name').value = '';
    $('program-description').value = '';
    $('program-renditions').value = '';
    $('program-save').textContent = 'Add Program';
    $('program-cancel').hidden = true;
    $('program-form-msg').textContent = '';
    $('program-form-msg').className = 'form-msg';
  }

  function startNewProgram() {
    resetProgramForm();
    $('program-name').focus();
  }

  function startEditProgram(program) {
    if (!program) return;
    app.editingProgram = program.id;
    $('program-form-title').textContent = `Configure Program · Edit #${program.id}`;
    $('program-name').value = String(program.name ?? '');
    $('program-description').value = String(program.description ?? '');
    const renditions = Array.isArray(program.renditions) ? program.renditions : [];
    $('program-renditions').value = renditions.every((item) => typeof item === 'string')
      ? renditions.join(', ')
      : JSON.stringify(renditions);
    $('program-save').textContent = 'Save Program';
    $('program-cancel').hidden = false;
    $('program-form-msg').textContent = '';
    $('program-form-msg').className = 'form-msg';
    $('program-name').focus();
  }

  async function handleProgramSubmit(event) {
    event.preventDefault();
    const msg = $('program-form-msg');
    msg.className = 'form-msg';
    const name = $('program-name').value.trim();
    const description = $('program-description').value.trim();
    const renditionsText = $('program-renditions').value.trim();
    if (!name) {
      msg.textContent = 'Program name is required.';
      msg.className = 'form-msg bad';
      $('program-name').focus();
      return;
    }
    const renditions = renditionsText
      ? renditionsText.split(',').map((part) => part.trim()).filter(Boolean)
      : [];
    const editing = Number.isInteger(app.editingProgram);
    const payload = { name, description, renditions };
    const save = $('program-save');
    save.disabled = true;
    try {
      const reply = editing
        ? await fetchJson(`/api/programs/${app.editingProgram}`, {
            method: 'PUT',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          })
        : await fetchJson('/api/programs', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          });
      const id = reply && reply.program ? reply.program.id : app.editingProgram;
      if (Number.isInteger(id)) app.selectedProgram = id;
      resetProgramForm();
      toast(editing ? `Program #${id} updated.` : `Program #${id} added.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Program save failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
    }
  }

  async function deleteSelectedProgram() {
    const program = app.programs.find((item) => item && item.id === app.selectedProgram);
    if (!program) return;
    try {
      await fetchJson(`/api/programs/${program.id}`, { method: 'DELETE' });
      if (app.editingProgram === program.id) resetProgramForm();
      app.selectedProgram = null;
      toast(`Program #${program.id} removed.`, 'ok');
      await refreshAll();
    } catch (err) {
      toast(`Remove program failed — ${err.message}`, 'error');
    }
  }

  /* ---------- Assets ---------- */

  function renderAssets(force = false) {
    const sig = JSON.stringify({ loaded: app.assetsLoaded, error: app.assetsError, assets: app.assets });
    if (!force && sig === app.sig.assets) return;
    app.sig.assets = sig;
    const list = $('asset-list');
    const empty = $('asset-empty');
    if (!list) return;
    if (!app.assetsLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, app.assetsError || 'Asset library unavailable.'));
      empty.hidden = true;
      return;
    }
    if (app.assets.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
      return;
    }
    empty.hidden = true;
    list.replaceChildren(...app.assets.map((asset) => el('li', { class: 'entity-item asset-row' },
      el('span', { class: 'entity-row' },
        el('span', { class: 'entity-name', text: String(asset.name ?? '') }),
        el('span', { class: 'entity-meta', text: `${Number(asset.size) || 0} bytes` })),
      el('div', { class: 'toolbar-actions' },
        el('button', {
          class: 'btn btn-sm btn-danger',
          type: 'button',
          title: `Remove ${String(asset.name ?? '')}`,
          onclick: () => deleteAsset(String(asset.name ?? '')),
        }, 'Remove')))));
  }

  function openAssetsDialog() {
    closeMenus();
    $('asset-msg').textContent = '';
    $('asset-msg').className = 'form-msg';
    renderAssets(true);
    openDialog('dialog-assets');
    const input = $('asset-file');
    if (input) input.focus();
  }

  function fileToBase64(file) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => {
        const result = typeof reader.result === 'string' ? reader.result : '';
        const comma = result.indexOf(',');
        resolve(comma >= 0 ? result.slice(comma + 1) : result);
      };
      reader.onerror = () => reject(new Error('could not read the selected file'));
      reader.readAsDataURL(file);
    });
  }

  async function handleAssetUpload(event) {
    event.preventDefault();
    const msg = $('asset-msg');
    const input = $('asset-file');
    const button = $('asset-upload');
    msg.textContent = '';
    msg.className = 'form-msg';
    const file = input.files && input.files[0];
    if (!file) {
      msg.textContent = 'Choose a file to upload.';
      msg.className = 'form-msg bad';
      return;
    }
    if (file.size > 5 * 1024 * 1024) {
      msg.textContent = 'File exceeds the 5 MB asset limit.';
      msg.className = 'form-msg bad';
      return;
    }
    button.disabled = true;
    const label = button.textContent;
    button.textContent = 'Uploading…';
    try {
      const content_base64 = await fileToBase64(file);
      const reply = await fetchJson('/api/assets', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name: file.name, content_base64 }),
      });
      const name = reply && reply.asset ? reply.asset.name : file.name;
      msg.textContent = `Uploaded ${name}.`;
      msg.className = 'form-msg ok';
      input.value = '';
      toast(`Asset ${name} uploaded.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Upload failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Asset upload failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
      button.textContent = label;
    }
  }

  async function deleteAsset(name) {
    try {
      await fetchJson(`/api/assets/${encodeURIComponent(name)}`, { method: 'DELETE' });
      toast(`Asset ${name} removed.`, 'ok');
      await refreshAll();
    } catch (err) {
      toast(`Remove asset failed — ${err.message}`, 'error');
    }
  }

  /* ---------- Encoders (live workers + stream/channel list) ---------- */

  function selectEncoder(id) {
    if (!Number.isInteger(id) || app.selectedEncoder === id) return;
    app.selectedEncoder = id;
    renderEncoders(true);
  }

  function openChannelFromStream(id) {
    if (!Number.isInteger(id)) return;
    app.selectedChannel = id;
    app.channelActionMsg = null;
    if (location.hash === '#/live/channels') {
      renderChannels(true);
    } else {
      location.hash = '#/live/channels';
    }
  }

  function renderEncoders(force = false) {
    if (app.channelsLoaded) {
      if (app.channels.length === 0) app.selectedEncoder = null;
      else if (app.selectedEncoder === null || !app.channels.some((channel) => channel && channel.id === app.selectedEncoder)) {
        app.selectedEncoder = app.channels[0].id;
      }
    }
    const sig = JSON.stringify({
      loaded: app.channelsLoaded,
      error: app.channelError,
      channels: app.channels,
      workersLoaded: app.workersLoaded,
      workers: app.workers,
      selected: app.selectedEncoder,
    });
    if (!force && sig === app.sig.encoders) return;
    app.sig.encoders = sig;

    const list = $('encoder-list');
    const empty = $('encoder-list-empty');
    if (!app.channelsLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, `Streams unavailable — ${app.channelError || 'the service did not answer.'}`));
      empty.hidden = true;
    } else if (app.channels.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
    } else {
      empty.hidden = true;
      list.replaceChildren(...app.channels.map((channel) => {
        const state = typeof channel.state === 'string' ? channel.state : 'Unknown';
        const selected = channel.id === app.selectedEncoder;
        return el('li', {},
          el('button', {
            type: 'button',
            class: `entity-item${selected ? ' is-selected' : ''}`,
            'data-encoder-id': String(channel.id),
            'aria-pressed': selected ? 'true' : 'false',
            title: `View encoder stream #${channel.id}`,
          },
            el('span', { class: 'entity-row' },
              el('span', { class: 'chan-id', text: `#${channel.id}` }),
              el('span', { class: 'entity-name', text: String(channel.name ?? '') }),
              el('span', { class: `badge badge-${stateClass(state)}`, text: state })),
            el('span', { class: 'entity-sub', text: String(channel.source ?? '') })));
      }));
    }

    const selected = app.channels.find((channel) => channel && channel.id === app.selectedEncoder) || null;
    const detail = $('encoder-detail-kv');
    if (!selected) {
      detail.replaceChildren(el('dd', { class: 'kv-empty' }, app.channelsLoaded ? 'No stream selected.' : 'Channel data unavailable.'));
    } else {
      const workers = selected.workers && typeof selected.workers === 'object' ? selected.workers : {};
      const running = ['program', 'encode', 'preview'].filter((key) => workers[key]).length;
      const rows = [
        ['Stream', `#${selected.id} · ${String(selected.name ?? '')}`],
        ['Source', String(selected.source ?? '—')],
        ['Program', String(selected.program || '—')],
        ['Video stream', String(selected.video_stream || '—')],
        ['Audio stream', String(selected.audio_stream || '—')],
        ['Description', String(selected.description || '—')],
        ['State', String(selected.state ?? '—')],
        ['Workers', `${running}/3 running`],
      ];
      const frag = [];
      for (const [term, value] of rows) frag.push(el('dt', { text: term }), el('dd', {}, el('code', { text: value })));
      detail.replaceChildren(...frag);
    }

    const body = $('encoder-streams-body');
    if (!app.channelsLoaded) {
      body.replaceChildren(el('tr', { class: 'empty-row' }, el('td', { colspan: '5' }, app.channelError || 'Channels unavailable.')));
    } else if (app.channels.length === 0) {
      body.replaceChildren(el('tr', { class: 'empty-row' },
        el('td', { colspan: '5' },
          el('strong', { text: 'No streams yet' }),
          ' Use Add a new stream. to create a channel; it appears here with its worker state.')));
    } else {
      body.replaceChildren(...app.channels.map((channel) => {
        const state = typeof channel.state === 'string' ? channel.state : 'Unknown';
        const actions = el('td', { class: 'col-actions' });
        actions.append(
          el('button', {
            class: 'btn btn-sm',
            type: 'button',
            title: `Open channel #${channel.id}`,
            onclick: () => openChannelFromStream(channel.id),
          }, 'Open'),
          ' ',
          el('button', {
            class: 'btn btn-sm',
            type: 'button',
            title: `Configure channel #${channel.id}`,
            onclick: () => openChannelDialog('edit', channel),
          }, 'Configure'),
        );
        return el('tr', {},
          el('td', {}, el('span', { class: 'chan-id', text: `#${channel.id}` }), ' ', String(channel.name ?? '')),
          el('td', {}, el('code', { text: String(channel.source ?? '') })),
          el('td', { text: String(channel.program || '—') }),
          el('td', {}, el('span', { class: `badge badge-${stateClass(state)}`, text: state })),
          actions);
      }));
    }
  }

  /* ---------- Schedules ---------- */

  function dateKeyFromMs(ms) {
    const date = new Date(ms);
    if (Number.isNaN(date.getTime())) return '';
    return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`;
  }

  function todayDateKey() {
    return dateKeyFromMs(Date.now());
  }

  function parseLocalDateTimeMs(dateText, timeText) {
    if (!dateText) return NaN;
    const time = timeText || '00:00';
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(dateText);
    const timeMatch = /^(\d{2}):(\d{2})/.exec(time);
    if (!match || !timeMatch) return NaN;
    const date = new Date(Number(match[1]), Number(match[2]) - 1, Number(match[3]), Number(timeMatch[1]), Number(timeMatch[2]), 0, 0);
    return date.getTime();
  }

  function scheduleChannelOptions(select, selectedId) {
    if (!select) return;
    const current = selectedId !== undefined ? selectedId : (select.value ? Number(select.value) : null);
    if (!app.channelsLoaded) {
      select.replaceChildren(el('option', { value: '' }, 'Channels unavailable'));
      return;
    }
    if (app.channels.length === 0) {
      select.replaceChildren(el('option', { value: '' }, 'No channels configured'));
      return;
    }
    const options = app.channels.map((channel) => el('option', { value: String(channel.id) }, `#${channel.id} · ${String(channel.name ?? '')}`));
    select.replaceChildren(...options);
    if (Number.isInteger(current) && app.channels.some((channel) => channel.id === current)) {
      select.value = String(current);
    } else if (app.selectedChannel !== null && app.channels.some((channel) => channel.id === app.selectedChannel)) {
      select.value = String(app.selectedChannel);
    } else {
      select.value = String(app.channels[0].id);
    }
  }

  function openScheduleDialog() {
    if (!app.calendarMonth) {
      const now = new Date();
      app.calendarMonth = new Date(now.getFullYear(), now.getMonth(), 1);
    }
    if (!app.selectedScheduleDate) app.selectedScheduleDate = todayDateKey();
    if (!$('schedule-date').value) $('schedule-date').value = app.selectedScheduleDate;
    if (!$('schedule-time').value) $('schedule-time').value = '12:00';
    scheduleChannelOptions($('schedule-channel'), app.selectedChannel);
    scheduleChannelOptions($('event-channel'), app.selectedChannel);
    $('schedule-msg').textContent = '';
    $('schedule-msg').className = 'form-msg';
    renderSchedules(true);
    renderCalendar();
    openDialog('dialog-schedule');
  }

  function shiftCalendarMonth(delta) {
    if (!app.calendarMonth) {
      const now = new Date();
      app.calendarMonth = new Date(now.getFullYear(), now.getMonth(), 1);
    }
    app.calendarMonth = new Date(app.calendarMonth.getFullYear(), app.calendarMonth.getMonth() + delta, 1);
    renderCalendar();
  }

  function selectCalendarDate(key) {
    app.selectedScheduleDate = key;
    $('schedule-date').value = key;
    const parts = key.split('-').map(Number);
    if (parts.length === 3 && parts.every(Number.isFinite)) {
      app.calendarMonth = new Date(parts[0], parts[1] - 1, 1);
    }
    renderCalendar();
  }

  function updateSelectedDateNote() {
    const note = $('calendar-selected-note');
    if (!note) return;
    if (!app.selectedScheduleDate) {
      note.textContent = 'Click a day to select it.';
      return;
    }
    const count = app.schedules.filter((schedule) => dateKeyFromMs(schedule.start_ms) === app.selectedScheduleDate).length;
    note.textContent = `Selected ${app.selectedScheduleDate} · ${count} scheduled stream${count === 1 ? '' : 's'}.`;
  }

  function renderCalendar() {
    const first = app.calendarMonth || new Date(new Date().getFullYear(), new Date().getMonth(), 1);
    const year = first.getFullYear();
    const month = first.getMonth();
    let title;
    try {
      title = first.toLocaleDateString([], { month: 'long', year: 'numeric' });
    } catch (_) {
      title = `${year}-${String(month + 1).padStart(2, '0')}`;
    }
    $('calendar-title').textContent = title;

    const grid = $('calendar-grid');
    const cells = [];
    for (const label of ['S', 'M', 'T', 'W', 'T', 'F', 'S']) {
      cells.push(el('span', { class: 'cal-weekday', role: 'columnheader', text: label }));
    }
    const startWeekday = new Date(year, month, 1).getDay();
    const todayKey = todayDateKey();
    for (let i = 0; i < 42; i += 1) {
      const date = new Date(year, month, 1 - startWeekday + i);
      const key = `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`;
      const daySchedules = app.schedules.filter((schedule) => dateKeyFromMs(schedule.start_ms) === key);
      const classes = ['cal-day'];
      if (date.getMonth() !== month) classes.push('is-outside');
      if (key === todayKey) classes.push('is-today');
      if (key === app.selectedScheduleDate) classes.push('is-selected');
      if (daySchedules.length > 0) classes.push('has-schedule');
      cells.push(el('button', {
        type: 'button',
        class: classes.join(' '),
        role: 'gridcell',
        'data-date': key,
        text: String(date.getDate()),
        title: `${date.toDateString()}${daySchedules.length ? ` · ${daySchedules.length} scheduled` : ''}`,
        'aria-label': date.toDateString(),
        'aria-pressed': key === app.selectedScheduleDate ? 'true' : 'false',
        onclick: () => selectCalendarDate(key),
      }));
    }
    grid.replaceChildren(...cells);
    updateSelectedDateNote();
  }

  function formatScheduleTime(ms) {
    const date = new Date(ms);
    if (Number.isNaN(date.getTime())) return String(ms);
    try {
      return date.toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });
    } catch (_) {
      return date.toISOString();
    }
  }

  function renderSchedules(force = false) {
    const sig = JSON.stringify({
      loaded: app.schedulesLoaded,
      error: app.schedulesError,
      schedules: app.schedules,
      selectedDate: app.selectedScheduleDate,
      channels: app.channels,
      channelsLoaded: app.channelsLoaded,
    });
    if (!force && sig === app.sig.schedules) return;
    app.sig.schedules = sig;

    const list = $('scheduled-list');
    const empty = $('scheduled-empty');
    if (!app.schedulesLoaded) {
      list.replaceChildren(el('li', { class: 'entity-note is-error' }, `Schedules unavailable — ${app.schedulesError || 'the service did not answer.'}`));
      empty.hidden = true;
    } else if (app.schedules.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
    } else {
      empty.hidden = true;
      const sorted = [...app.schedules].sort((a, b) => (Number(a.start_ms) || 0) - (Number(b.start_ms) || 0));
      list.replaceChildren(...sorted.map((schedule) => {
        const channel = app.channels.find((item) => item && item.id === schedule.channel_id);
        const channelName = channel ? String(channel.name ?? '') : `Channel #${schedule.channel_id}`;
        const note = typeof schedule.note === 'string' && schedule.note.trim() ? schedule.note : 'Channel activation';
        return el('li', { class: 'entity-item scheduled-item' },
          el('div', { class: 'scheduled-main' },
            el('span', { class: 'entity-name', text: note }),
            el('span', { class: 'entity-sub', text: `${formatScheduleTime(schedule.start_ms)} · ${channelName} (#${schedule.channel_id}) · schedule #${schedule.id}` })),
          el('div', { class: 'scheduled-actions' },
            el('button', {
              class: 'btn btn-sm btn-danger',
              type: 'button',
              title: `Delete schedule #${schedule.id}`,
              onclick: () => deleteSchedule(schedule.id),
            }, 'Delete')));
      }));
    }
    scheduleChannelOptions($('schedule-channel'));
    scheduleChannelOptions($('event-channel'));
    if ($('dialog-schedule').open) renderCalendar();
  }

  async function handleScheduleSubmit(event) {
    event.preventDefault();
    const msg = $('schedule-msg');
    msg.className = 'form-msg';
    const channelId = Number($('schedule-channel').value);
    const date = $('schedule-date').value;
    const time = $('schedule-time').value;
    const note = $('schedule-note').value.trim();
    if (!Number.isInteger(channelId) || channelId <= 0) {
      msg.textContent = 'Select a channel first.';
      msg.className = 'form-msg bad';
      return;
    }
    const startMs = parseLocalDateTimeMs(date, time);
    if (!Number.isFinite(startMs) || startMs <= 0) {
      msg.textContent = 'Pick a valid date and time.';
      msg.className = 'form-msg bad';
      return;
    }
    const payload = { channel_id: channelId, start_ms: startMs };
    if (note) payload.note = note;
    const button = $('schedule-save');
    button.disabled = true;
    try {
      const reply = await fetchJson('/api/schedules', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      const id = reply && reply.id;
      $('schedule-note').value = '';
      app.selectedScheduleDate = dateKeyFromMs(startMs);
      msg.textContent = `Schedule #${id} saved for ${formatScheduleTime(startMs)}.`;
      msg.className = 'form-msg ok';
      toast(`Schedule #${id} saved.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Schedule save failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
    }
  }

  async function deleteSchedule(id) {
    try {
      await fetchJson(`/api/schedules/${id}`, { method: 'DELETE' });
      toast(`Schedule #${id} removed.`, 'ok');
      await refreshAll();
    } catch (err) {
      toast(`Remove schedule failed — ${err.message}`, 'error');
    }
  }

  function openEventDialog() {
    if (!app.calendarMonth) {
      const now = new Date();
      app.calendarMonth = new Date(now.getFullYear(), now.getMonth(), 1);
    }
    const selectedDate = $('schedule-date').value || app.selectedScheduleDate || todayDateKey();
    scheduleChannelOptions($('event-channel'), app.selectedChannel);
    const now = new Date();
    const pad = (value) => String(value).padStart(2, '0');
    const localDateTime = (date) => `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
    const startMs = parseLocalDateTimeMs(selectedDate, `${pad(now.getHours())}:${pad(now.getMinutes())}`);
    const startValue = `${selectedDate}T${pad(now.getHours())}:${pad(now.getMinutes())}`;
    const endValue = localDateTime(new Date((Number.isFinite(startMs) ? startMs : now.getTime()) + 60 * 60 * 1000));
    $('event-start').value = startValue;
    $('event-end').value = endValue;
    $('event-title').value = '';
    $('event-schedule').value = 'Once';
    for (const box of document.querySelectorAll('[data-event-weekday]')) box.checked = false;
    $('event-time-start').value = `${pad(now.getHours())}:${pad(now.getMinutes())}`;
    $('event-time-end').value = `${pad((now.getHours() + 1) % 24)}:${pad(now.getMinutes())}`;
    $('event-range-start').value = selectedDate;
    const rangeEnd = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 30);
    $('event-range-end').value = `${rangeEnd.getFullYear()}-${pad(rangeEnd.getMonth() + 1)}-${pad(rangeEnd.getDate())}`;
    $('event-msg').textContent = '';
    openDialog('dialog-channel-event');
    $('event-title').focus();
  }

  async function handleEventSave() {
    const msg = $('event-msg');
    msg.textContent = '';
    const channelId = Number($('event-channel').value);
    if (!Number.isInteger(channelId) || channelId <= 0) {
      msg.textContent = 'Select a channel first.';
      return;
    }
    const scheduleType = $('event-schedule').value;
    const weekdays = [];
    const names = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
    for (const box of document.querySelectorAll('[data-event-weekday]')) {
      if (box.checked) {
        const index = Number(box.dataset.eventWeekday);
        if (Number.isInteger(index) && names[index]) weekdays.push(names[index]);
      }
    }
    const startText = $('event-start').value;
    const endText = $('event-end').value;
    const rangeStart = $('event-range-start').value;
    const rangeEnd = $('event-range-end').value;
    const timeStart = $('event-time-start').value;
    const timeEnd = $('event-time-end').value;
    let startMs = NaN;
    let endMs = NaN;
    if (startText) {
      startMs = new Date(startText).getTime();
      if (endText) endMs = new Date(endText).getTime();
    } else if (rangeStart || timeStart) {
      startMs = parseLocalDateTimeMs(rangeStart || todayDateKey(), timeStart || '00:00');
      if (rangeEnd || timeEnd) {
        endMs = parseLocalDateTimeMs(rangeEnd || rangeStart || todayDateKey(), timeEnd || timeStart || '00:00');
      }
    }
    if (rangeStart && rangeEnd && rangeEnd < rangeStart) {
      msg.textContent = 'Invalid range.';
      return;
    }
    if (!Number.isFinite(startMs) || startMs <= 0) {
      msg.textContent = 'Enter a valid start date/time.';
      return;
    }
    if (Number.isFinite(endMs) && endMs <= startMs) {
      msg.textContent = 'Invalid range.';
      return;
    }
    const title = $('event-title').value.trim();
    let prefix = `[${scheduleType}`;
    if (scheduleType === 'Weekly' && weekdays.length) prefix += ` ${weekdays.join(',')}`;
    prefix += ']';
    const channel = app.channels.find((item) => item && item.id === channelId);
    const fallbackTitle = channel ? String(channel.name ?? '') : `Channel #${channelId}`;
    const note = `${prefix} ${title || fallbackTitle}`.trim();
    const save = $('event-save');
    save.disabled = true;
    try {
      const reply = await fetchJson('/api/schedules', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ channel_id: channelId, start_ms: startMs, note }),
      });
      const id = reply && reply.id;
      app.selectedScheduleDate = dateKeyFromMs(startMs);
      $('schedule-date').value = app.selectedScheduleDate;
      if (startMs) {
        const d = new Date(startMs);
        app.calendarMonth = new Date(d.getFullYear(), d.getMonth(), 1);
      }
      closeDialog('dialog-channel-event');
      toast(`Scheduled event #${id} saved.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      toast(`Event save failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
    }
  }

  /* ---------- Workers (two live panels: Encoders + Workers diagnostics) ---------- */

  function fillWorkerPanel(pillId, activeId, idleId, totalId, listId, emptyId, text, loaded) {
    $(pillId).textContent = text.pill;
    $(activeId).textContent = text.active;
    $(idleId).textContent = text.idle;
    $(totalId).textContent = text.total;

    const list = $(listId);
    const empty = $(emptyId);
    if (!loaded) {
      list.replaceChildren();
      empty.hidden = false;
      empty.replaceChildren(el('strong', { text: 'Workers unavailable' }), app.workersError || 'The service did not answer. Retrying every 1.5 s.');
      return;
    }
    const workers = app.workers.workers;
    if (workers.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
      empty.replaceChildren(
        el('strong', { text: 'No worker slots yet' }),
        'Every channel owns three slots — Program, Encode and Preview — shown here as soon as a channel exists.',
      );
      return;
    }
    empty.hidden = true;

    const groups = [];
    const byKey = new Map();
    for (const row of workers) {
      const key = String(row.channel_id);
      let group = byKey.get(key);
      if (!group) {
        group = { id: row.channel_id, name: row.channel_name, rows: [] };
        byKey.set(key, group);
        groups.push(group);
      }
      group.rows.push(row);
    }

    list.replaceChildren(...groups.map((group) => {
      const running = group.rows.filter((row) => row.running).length;
      return el('li', { class: 'worker-group' },
        el('div', { class: 'worker-group-head' },
          el('span', {}, el('span', { class: 'chan-id', text: `#${group.id}` }), String(group.name ?? '')),
          el('span', { class: 'worker-pill', text: `${running}/${group.rows.length} running` })),
        el('ul', {}, ...group.rows.map((row) => {
          const on = Boolean(row.running);
          return el('li', { class: `worker-row ${on ? 'on' : 'off'}` },
            el('span', { class: 'worker-kind' },
              el('span', { class: 'worker-dot', 'aria-hidden': 'true' }),
              capitalize(String(row.kind || ''))),
            el('span', { class: 'worker-state', text: on ? 'running' : 'stopped' }));
        })));
    }));
  }

  function renderWorkers(force = false) {
    const sig = JSON.stringify({ loaded: app.workersLoaded, error: app.workersError, workers: app.workers });
    if (!force && sig === app.sig.workers) return;
    app.sig.workers = sig;

    const loaded = app.workersLoaded;
    const active = loaded ? app.workers.active : 0;
    const total = loaded ? app.workers.total : 0;
    const text = {
      pill: loaded ? `${active} active / ${total} total` : 'unavailable',
      active: loaded ? String(active) : '—',
      idle: loaded ? String(Math.max(0, total - active)) : '—',
      total: loaded ? String(total) : '—',
    };
    fillWorkerPanel('workers-pill', 'workers-active', 'workers-idle', 'workers-total', 'worker-list', 'worker-empty', text, loaded);
    fillWorkerPanel('diag-workers-pill', 'diag-workers-active', 'diag-workers-idle', 'diag-workers-total', 'diag-worker-list', 'diag-worker-empty', text, loaded);
  }

  /* ---------- Outputs / Packages ---------- */

  function validateOutputs(o) {
    const errors = [];
    const endpoint = typeof o.endpoint === 'string' ? o.endpoint : '';
    if (!(endpoint.startsWith('http://') || endpoint.startsWith('https://'))) {
      errors.push('endpoint must start with lowercase http:// or https://');
    } else {
      const rest = endpoint.slice(endpoint.indexOf('://') + 3);
      const authority = rest.split(/[/?#]/)[0];
      if (!rest || /[\s\u0000-\u001f\u007f]/.test(endpoint) || !authority || authority.startsWith(':')) {
        errors.push('endpoint must contain a host and no whitespace or control characters');
      }
    }
    if (typeof o.bucket !== 'string' || !o.bucket.trim()) errors.push('bucket must not be empty');
    if (typeof o.access_key !== 'string' || !o.access_key.trim()) errors.push('access key must not be empty');
    if (typeof o.secret_key !== 'string' || !o.secret_key.trim()) errors.push('secret key must not be empty');
    if (o.mode !== 'push' && o.mode !== 'deploy') errors.push("mode must be 'push' or 'deploy'");
    return errors;
  }

  function fillOutputsForm(outputs) {
    if (!outputs || typeof outputs !== 'object') return;
    $('output-mode').value = outputs.mode === 'deploy' ? 'deploy' : 'push';
    $('output-bucket').value = typeof outputs.bucket === 'string' ? outputs.bucket : '';
    $('output-endpoint').value = typeof outputs.endpoint === 'string' ? outputs.endpoint : '';
    $('output-access-key').value = typeof outputs.access_key === 'string' ? outputs.access_key : '';
    $('output-secret').value = '';
  }

  function readOutputsForm() {
    return {
      endpoint: $('output-endpoint').value.trim(),
      bucket: $('output-bucket').value.trim(),
      access_key: $('output-access-key').value.trim(),
      secret_key: $('output-secret').value.trim(),
      mode: $('output-mode').value,
    };
  }

  function outputsSecretAvailable() {
    if ($('output-secret').value.trim()) return true;
    if (app.importedSecretPresent) return true;
    return Boolean(app.outputs && typeof app.outputs.secret_key === 'string' && app.outputs.secret_key.trim());
  }

  function validateOutputsForm(showToast) {
    const form = readOutputsForm();
    const errors = validateOutputs({ ...form, secret_key: outputsSecretAvailable() ? 'present' : '' });
    const msg = $('outputs-form-msg');
    if (errors.length === 0) {
      msg.textContent = 'Validation passed — endpoint, bucket, keys and mode satisfy the rules in outputs.rs.';
      msg.className = 'form-msg ok';
      if (showToast) toast('Package validation passed.', 'ok');
      return true;
    }
    msg.textContent = `Validation failed: ${errors.join('; ')}.`;
    msg.className = 'form-msg bad';
    if (showToast) toast('Package validation failed — see the form message.', 'error');
    return false;
  }

  async function saveOutputs() {
    const msg = $('outputs-form-msg');
    const local = readOutputsForm();
    const secret = local.secret_key || (app.outputs && typeof app.outputs.secret_key === 'string' ? app.outputs.secret_key : '');
    const errors = validateOutputs({ ...local, secret_key: secret });
    if (errors.length > 0) {
      msg.textContent = `Validation failed: ${errors.join('; ')}.`;
      msg.className = 'form-msg bad';
      toast('Package validation failed — see the form message.', 'error');
      return;
    }
    const payload = { ...local, secret_key: secret };
    const button = $('outputs-save');
    button.disabled = true;
    const label = button.textContent;
    button.textContent = 'Saving…';
    try {
      const reply = await fetchJson('/api/outputs/config', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      if (reply && reply.outputs && typeof reply.outputs === 'object') {
        app.outputs = reply.outputs;
        app.outputsLoaded = true;
        app.outputsError = '';
      }
      app.outputsFormDirty = false;
      app.importedSecretPresent = false;
      $('output-secret').value = '';
      msg.textContent = 'Saved — the validated output configuration is stored in the running service.';
      msg.className = 'form-msg ok';
      toast('Output package saved.', 'ok');
      app.sig.outputs = '';
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Save package failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
      button.textContent = label;
    }
  }

  function previewOutputTarget() {
    const note = $('outputs-preview-note');
    if (!app.outputsLoaded || !app.outputs) {
      const text = 'Output configuration unavailable.';
      if (note) note.textContent = text;
      toast(text, 'error');
      return;
    }
    const o = app.outputs;
    const target = `${display(o.mode)} → ${display(o.bucket)} @ ${display(o.endpoint)}`;
    if (note) note.textContent = `Preview target: ${target} (access key ${display(o.access_key)}, secret hidden).`;
    toast(`Output target: ${target}`, 'info');
  }

  function resetOutputsForm() {
    app.outputsFormDirty = false;
    app.importedSecretPresent = false;
    fillOutputsForm(app.outputs || { mode: 'push', bucket: '', endpoint: '', access_key: '' });
    const msg = $('outputs-form-msg');
    if (app.outputsLoaded && app.outputs) {
      msg.textContent = 'Reset to the configuration last read from GET /api/outputs/config.';
      msg.className = 'form-msg';
    } else {
      msg.textContent = '';
      msg.className = 'form-msg';
    }
  }

  function renderOutputs(force = false) {
    const sig = JSON.stringify({ loaded: app.outputsLoaded, error: app.outputsError, outputs: app.outputs });
    const changed = sig !== app.sig.outputs;
    if (!force && !changed) return;
    app.sig.outputs = sig;

    const kv = $('outputs-kv');
    const note = $('outputs-note');
    const pill = $('outputs-pill');
    const packageList = $('package-list');

    if (!app.outputsLoaded || !app.outputs) {
      pill.textContent = 'unavailable';
      pill.className = 'pill pill-bad';
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, 'Output configuration could not be loaded.'));
      note.className = 'status-line bad';
      note.textContent = app.outputsError || 'GET /api/outputs/config did not answer.';
      packageList.replaceChildren(el('li', { class: 'entity-note is-error' }, 'Package unavailable — output configuration could not be loaded.'));
      updateChannelDialogOutputs();
      return;
    }

    const o = app.outputs;
    const errors = validateOutputs(o);
    const mode = typeof o.mode === 'string' ? o.mode : '—';
    const rows = [
      ['Mode', el('span', { class: `badge ${mode === 'deploy' ? 'badge-complete' : 'badge-queued'}`, text: mode })],
      ['Bucket', el('code', { text: display(o.bucket) })],
      ['Endpoint', el('code', { text: display(o.endpoint) })],
      ['Access key', el('code', { text: display(o.access_key) })],
      ['Secret key', typeof o.secret_key === 'string' && o.secret_key
        ? el('span', { class: 'kv-ok', text: 'configured (hidden)' })
        : el('span', { class: 'kv-bad', text: 'missing' })],
    ];
    const frag = [];
    for (const [term, node] of rows) frag.push(el('dt', { text: term }), el('dd', {}, node));
    kv.replaceChildren(...frag);

    packageList.replaceChildren(el('li', { class: 'entity-item' },
      el('span', { class: 'entity-row' },
        el('span', { class: 'entity-name', text: display(o.bucket) }),
        el('span', { class: `badge ${mode === 'deploy' ? 'badge-complete' : 'badge-queued'}`, text: mode })),
      el('span', { class: 'entity-meta' }, el('code', { text: display(o.endpoint) }))));

    if (errors.length === 0) {
      pill.textContent = 'config valid';
      pill.className = 'pill pill-ok';
      note.className = 'status-line ok';
      note.textContent = 'Configuration valid — endpoint, bucket, credentials and mode pass local validation. Validation is pure: no network probe or upload happens in this slice.';
    } else {
      pill.textContent = 'needs attention';
      pill.className = 'pill pill-bad';
      note.className = 'status-line bad';
      note.textContent = `Validation failed: ${errors.join('; ')}.`;
    }

    updateChannelDialogOutputs();
    if (changed && !app.outputsFormDirty) {
      fillOutputsForm(o);
      $('outputs-form-msg').textContent = '';
      $('outputs-form-msg').className = 'form-msg';
    }
  }

  /* ---------- SNMP (two live panels: SNMP screen + Settings Advanced tab) ---------- */

  function fillSnmpPanel(pillId, kvId, noteId) {
    const kv = $(kvId);
    const note = $(noteId);
    const pill = $(pillId);

    if (app.snmpState === 'loading') {
      pill.textContent = 'Loading…';
      pill.className = 'pill';
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, 'Reading SNMP configuration…'));
      return;
    }
    if (app.snmpState === 'absent') {
      pill.textContent = 'route absent';
      pill.className = 'pill pill-quiet';
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, 'GET /api/snmp is not exposed by this server.'));
      note.className = 'status-line';
      note.textContent = 'This build does not publish SNMP configuration over HTTP; use the document written by ocstream gen-config instead.';
      return;
    }
    if (app.snmpState === 'error' || !app.snmp) {
      pill.textContent = 'unavailable';
      pill.className = 'pill pill-bad';
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, 'SNMP configuration could not be loaded.'));
      note.className = 'status-line bad';
      note.textContent = app.snmpError || 'GET /api/snmp did not answer.';
      return;
    }

    const data = app.snmp;
    const snmp = data.snmp && typeof data.snmp === 'object' ? data.snmp : {};
    const oids = data.snmp_oids && typeof data.snmp_oids === 'object' ? data.snmp_oids : {};
    const objectCount = oids.objects && typeof oids.objects === 'object' ? Object.keys(oids.objects).length : 0;
    const enabled = Boolean(snmp.enabled);
    const valid = Boolean(data.valid);

    const rows = [
      ['Agent', el('span', { class: `badge ${enabled ? 'badge-queued' : 'badge-waiting'}`, text: enabled ? 'enabled' : 'disabled' })],
      ['Community', el('code', { text: display(snmp.community) })],
      ['Trap target', snmp.trap_destination
        ? el('code', { text: String(snmp.trap_destination) })
        : el('span', { class: 'kv-muted', text: 'none configured' })],
      ['Enterprise base', el('code', { text: display(oids.enterprise_base) })],
      ['OID objects', el('span', { text: `${objectCount} mapped` })],
      ['Validation', valid
        ? el('span', { class: 'kv-ok', text: 'valid' })
        : el('span', { class: 'kv-bad', text: 'invalid' })],
    ];
    const frag = [];
    for (const [term, node] of rows) frag.push(el('dt', { text: term }), el('dd', {}, node));
    kv.replaceChildren(...frag);

    if (valid) {
      pill.textContent = enabled ? 'enabled · valid' : 'disabled · valid';
      pill.className = 'pill pill-ok';
      note.className = 'status-line ok';
      note.textContent = 'Agent and OID map pass validation. The placeholder enterprise number is documentation-only (IANA 32473) until replaced; SNMP packet processing is not part of this slice.';
    } else {
      pill.textContent = 'config invalid';
      pill.className = 'pill pill-bad';
      note.className = 'status-line bad';
      note.textContent = `Validation failed: ${data.error || 'unknown SNMP configuration error'}.`;
    }
  }

  function renderSnmp(force = false) {
    const sig = JSON.stringify({ state: app.snmpState, error: app.snmpError, snmp: app.snmp });
    if (!force && sig === app.sig.snmp) return;
    app.sig.snmp = sig;
    fillSnmpPanel('snmp-pill', 'snmp-kv', 'snmp-note');
    fillSnmpPanel('settings-snmp-pill', 'settings-snmp-kv', 'settings-snmp-note');
  }

  /* ---------- Settings dialog ---------- */

  function selectSettingsTab(name, focusTab = false) {
    for (const tab of document.querySelectorAll('[data-settings-tab]')) {
      const active = tab.dataset.settingsTab === name;
      tab.classList.toggle('is-active', active);
      tab.setAttribute('aria-selected', active ? 'true' : 'false');
      tab.tabIndex = active ? 0 : -1;
      if (active && focusTab) tab.focus();
    }
    for (const panel of document.querySelectorAll('[data-settings-panel]')) {
      panel.hidden = panel.dataset.settingsPanel !== name;
    }
  }

  function cloneJson(value) {
    return JSON.parse(JSON.stringify(value));
  }

  function fallbackSettings() {
    return {
      network: { interface: 'loopback', ws_port: 8083, rest_port: 18000 },
      external_resources: { resources: [] },
      notifications: { email_enabled: false, email: '', snmp_traps: false },
      thumbnails: { width: 320, height: 180, interval: 10 },
      social_accounts: { accounts: [] },
      audio_descriptions: { descriptions: [] },
      advanced: { log_level: 'info', debug: false },
    };
  }

  function settingsListItems(section, key) {
    if (!app.settingsDraft) return [];
    const sectionObj = configObject(app.settingsDraft[section]);
    const list = sectionObj[key];
    return Array.isArray(list) ? list : [];
  }

  function renderSettingsLists() {
    const renderList = (listId, emptyId, items, labelFn, removeFn) => {
      const list = $(listId);
      const empty = $(emptyId);
      if (!list || !empty) return;
      if (!items.length) {
        list.replaceChildren();
        empty.hidden = false;
        return;
      }
      empty.hidden = true;
      list.replaceChildren(...items.map((item, index) => el('li', { class: 'entity-item scheduled-item' },
        el('div', { class: 'scheduled-main' }, labelFn(item)),
        el('div', { class: 'scheduled-actions' },
          el('button', { class: 'btn btn-sm btn-danger', type: 'button', title: 'Remove this entry.', onclick: () => removeSettingsListItem('', '', index, removeFn) }, 'Remove')))));
    };
    renderList('settings-resources-list', 'settings-resources-empty', settingsListItems('external_resources', 'resources'), (item) => [
      el('span', { class: 'entity-name', text: String(item.name ?? '') }),
      el('span', { class: 'entity-sub', text: String(item.location ?? '') }),
    ], { section: 'external_resources', key: 'resources' });
    renderList('settings-social-list', 'settings-social-empty', settingsListItems('social_accounts', 'accounts'), (item) => [
      el('span', { class: 'entity-name', text: String(item.account ?? '') }),
      el('span', { class: 'entity-sub', text: String(item.provider ?? '') }),
    ], { section: 'social_accounts', key: 'accounts' });
    renderList('settings-audio-list', 'settings-audio-empty', settingsListItems('audio_descriptions', 'descriptions'), (item) => [
      el('span', { class: 'entity-name', text: String(item.name ?? '') }),
      el('span', { class: 'entity-sub', text: String(item.descriptor ?? '') }),
    ], { section: 'audio_descriptions', key: 'descriptions' });
  }

  function removeSettingsListItem(_section, _key, index, target) {
    if (!app.settingsDraft || !target) return;
    const list = cloneJson(settingsListItems(target.section, target.key));
    list.splice(index, 1);
    if (!app.settingsDraft[target.section] || typeof app.settingsDraft[target.section] !== 'object') app.settingsDraft[target.section] = {};
    app.settingsDraft[target.section][target.key] = list;
    renderSettingsLists();
  }

  function fillSettingsForm() {
    const s = app.settingsDraft || fallbackSettings();
    const network = configObject(s.network);
    $('settings-interface').value = network.interface === 'all' ? 'all' : 'loopback';
    $('settings-ws-port').value = Number.isFinite(Number(network.ws_port)) ? String(network.ws_port) : '8083';
    $('settings-rest-port').value = Number.isFinite(Number(network.rest_port)) ? String(network.rest_port) : '18000';
    const n = configObject(s.notifications);
    $('settings-notify-email-enabled').checked = Boolean(n.email_enabled);
    $('settings-notify-snmp').checked = Boolean(n.snmp_traps);
    $('settings-notify-email').value = typeof n.email === 'string' ? n.email : '';
    const t = configObject(s.thumbnails);
    $('settings-thumb-width').value = Number.isFinite(Number(t.width)) ? String(t.width) : '320';
    $('settings-thumb-height').value = Number.isFinite(Number(t.height)) ? String(t.height) : '180';
    $('settings-thumb-interval').value = Number.isFinite(Number(t.interval)) ? String(t.interval) : '10';
    const a = configObject(s.advanced);
    $('settings-log-level').value = ['debug', 'info', 'warn', 'error'].includes(a.log_level) ? a.log_level : 'info';
    $('settings-debug').checked = Boolean(a.debug);
    for (const id of ['settings-resource-name', 'settings-resource-location', 'settings-social-provider', 'settings-social-account', 'settings-audio-name', 'settings-audio-descriptor']) {
      $(id).value = '';
    }
    for (const id of ['settings-resource-msg', 'settings-social-msg', 'settings-audio-msg']) {
      $(id).textContent = '';
      $(id).className = 'form-msg';
    }
    renderSettingsLists();
  }

  async function openSettings() {
    closeMenus();
    try {
      const reply = await fetchJson('/api/settings');
      if (reply && reply.settings && typeof reply.settings === 'object') {
        app.settings = reply.settings;
        app.settingsLoaded = true;
        app.settingsError = '';
      }
    } catch (err) {
      if (!app.settings) app.settings = fallbackSettings();
      toast(`Using cached settings — ${err.message}`, 'error');
    }
    app.settingsDraft = cloneJson(app.settings || fallbackSettings());
    $('settings-msg').textContent = '';
    $('settings-msg').className = 'form-msg';
    fillSettingsForm();
    selectSettingsTab('network');
    openDialog('dialog-settings');
  }

  function addSettingsListItem(section, key, item, msgId, fields) {
    const msg = $(msgId);
    msg.className = 'form-msg';
    for (const [inputId, label] of fields) {
      if (!$(inputId).value.trim()) {
        msg.textContent = `${label} is required.`;
        msg.className = 'form-msg bad';
        $(inputId).focus();
        return;
      }
    }
    if (!app.settingsDraft) app.settingsDraft = fallbackSettings();
    const list = cloneJson(settingsListItems(section, key));
    list.push(item);
    if (!app.settingsDraft[section] || typeof app.settingsDraft[section] !== 'object') app.settingsDraft[section] = {};
    app.settingsDraft[section][key] = list;
    msg.textContent = 'Added to the draft; press Save to persist.';
    msg.className = 'form-msg ok';
    for (const [inputId] of fields) $(inputId).value = '';
    renderSettingsLists();
  }

  function handleResourceAdd() {
    const name = $('settings-resource-name').value.trim();
    const location = $('settings-resource-location').value.trim();
    addSettingsListItem('external_resources', 'resources', { name, location }, 'settings-resource-msg', [
      ['settings-resource-name', 'Resource name'],
      ['settings-resource-location', 'Resource location'],
    ]);
  }

  function handleSocialAdd() {
    const provider = $('settings-social-provider').value.trim();
    const account = $('settings-social-account').value.trim();
    addSettingsListItem('social_accounts', 'accounts', { provider, account }, 'settings-social-msg', [
      ['settings-social-provider', 'Provider'],
      ['settings-social-account', 'Account'],
    ]);
  }

  function handleAudioAdd() {
    const name = $('settings-audio-name').value.trim();
    const descriptor = $('settings-audio-descriptor').value.trim();
    addSettingsListItem('audio_descriptions', 'descriptions', { name, descriptor }, 'settings-audio-msg', [
      ['settings-audio-name', 'Name'],
      ['settings-audio-descriptor', 'Descriptor'],
    ]);
  }

  async function handleSettingsSave() {
    const msg = $('settings-msg');
    msg.textContent = '';
    msg.className = 'form-msg';
    const toInt = (id) => {
      const raw = $(id).value.trim();
      if (!/^\d+$/.test(raw)) return NaN;
      return Number(raw);
    };
    const wsPort = toInt('settings-ws-port');
    const restPort = toInt('settings-rest-port');
    const thumbWidth = toInt('settings-thumb-width');
    const thumbHeight = toInt('settings-thumb-height');
    const thumbInterval = toInt('settings-thumb-interval');
    const emailEnabled = $('settings-notify-email-enabled').checked;
    const email = $('settings-notify-email').value.trim();
    const invalid = (text) => {
      msg.textContent = text;
      msg.className = 'form-msg bad';
    };
    if (!(wsPort >= 1 && wsPort <= 65535)) return invalid('WebSocket port must be an integer in 1..=65535.');
    if (!(restPort >= 1 && restPort <= 65535)) return invalid('REST API port must be an integer in 1..=65535.');
    if (!(thumbWidth >= 16 && thumbWidth <= 7680)) return invalid('Thumbnail width must be an integer in 16..=7680.');
    if (!(thumbHeight >= 16 && thumbHeight <= 4320)) return invalid('Thumbnail height must be an integer in 16..=4320.');
    if (!(thumbInterval >= 1 && thumbInterval <= 3600)) return invalid('Thumbnail interval must be an integer in 1..=3600.');
    if (email && (!email.includes('@') || /\s/.test(email) || email.startsWith('@') || email.endsWith('@'))) {
      return invalid('Notification email must be a valid email address.');
    }
    if (emailEnabled && !email) return invalid('Notification email is required when email notifications are enabled.');
    const payload = {
      network: { interface: $('settings-interface').value, ws_port: wsPort, rest_port: restPort },
      external_resources: { resources: cloneJson(settingsListItems('external_resources', 'resources')) },
      notifications: { email_enabled: emailEnabled, email, snmp_traps: $('settings-notify-snmp').checked },
      thumbnails: { width: thumbWidth, height: thumbHeight, interval: thumbInterval },
      social_accounts: { accounts: cloneJson(settingsListItems('social_accounts', 'accounts')) },
      audio_descriptions: { descriptions: cloneJson(settingsListItems('audio_descriptions', 'descriptions')) },
      advanced: { log_level: $('settings-log-level').value, debug: $('settings-debug').checked },
    };
    const button = $('settings-save');
    button.disabled = true;
    const label = button.textContent;
    button.textContent = 'Saving…';
    try {
      const reply = await fetchJson('/api/settings', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      if (reply && reply.settings && typeof reply.settings === 'object') {
        app.settings = reply.settings;
        app.settingsLoaded = true;
        app.settingsDraft = cloneJson(reply.settings);
      }
      closeDialog('dialog-settings');
      toast('Settings saved.', 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Save failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Save settings failed — ${err.message}`, 'error');
    } finally {
      button.disabled = false;
      button.textContent = label;
    }
  }

  /* ---------- System menu actions: export / import / logs / about / password ---------- */

  function downloadJson(data, filename) {
    const blob = new Blob([JSON.stringify(data, null, 2) + '\n'], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const anchor = el('a', { href: url, download: filename });
    document.body.append(anchor);
    anchor.click();
    anchor.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1500);
  }

  async function exportConfiguration() {
    closeMenus();
    try {
      const [channelsRes, outputsRes, settingsRes, sourcesRes, programsRes, schedulesRes] = await Promise.all([
        fetchJson('/api/channels'),
        fetchJson('/api/outputs/config'),
        fetchJson('/api/settings'),
        fetchJson('/api/sources'),
        fetchJson('/api/programs'),
        fetchJson('/api/schedules'),
      ]);
      const doc = {
        format: 'opencapture-stream/configuration@1',
        product: 'OpenCapture Stream',
        version: app.version || '0.1.0',
        exported_at: new Date().toISOString(),
        channels: Array.isArray(channelsRes.channels) ? channelsRes.channels : [],
        outputs: outputsRes.outputs && typeof outputsRes.outputs === 'object' ? outputsRes.outputs : {},
        settings: settingsRes.settings && typeof settingsRes.settings === 'object' ? settingsRes.settings : {},
        sources: Array.isArray(sourcesRes.sources) ? sourcesRes.sources : [],
        programs: Array.isArray(programsRes.programs) ? programsRes.programs : [],
        schedules: Array.isArray(schedulesRes.schedules) ? schedulesRes.schedules : [],
      };
      downloadJson(doc, 'opencapture-stream-config.json');
      toast(`Exported configuration: ${doc.channels.length} channel(s), ${doc.sources.length} source(s), ${doc.programs.length} program(s), ${doc.schedules.length} schedule(s), outputs and settings.`, 'ok');
    } catch (err) {
      toast(`Export failed — ${err.message}`, 'error');
    }
  }

  function handleImportFile(event) {
    const input = event.target;
    const file = input.files && input.files[0];
    if (!file) return;
    file.text().then(async (text) => {
      let doc;
      try {
        doc = JSON.parse(text);
      } catch (err) {
        throw new Error(`not valid JSON (${err.message})`);
      }
      if (!doc || typeof doc !== 'object' || Array.isArray(doc)) throw new Error('expected a JSON object');
      const payload = {};
      if (doc.outputs !== undefined) {
        if (!doc.outputs || typeof doc.outputs !== 'object' || Array.isArray(doc.outputs)) throw new Error("'outputs' must be an object");
        payload.outputs = doc.outputs;
      }
      if (doc.settings !== undefined) {
        if (!doc.settings || typeof doc.settings !== 'object' || Array.isArray(doc.settings)) throw new Error("'settings' must be an object");
        payload.settings = doc.settings;
      }
      for (const key of ['sources', 'programs', 'schedules']) {
        if (doc[key] !== undefined) {
          if (!Array.isArray(doc[key])) throw new Error(`'${key}' must be an array`);
          payload[key] = doc[key];
        }
      }
      if (Object.keys(payload).length === 0) {
        throw new Error("expected at least one of 'outputs', 'settings', 'sources', 'programs', 'schedules'");
      }
      const reply = await fetchJson('/api/config/import', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      const applied = reply && Array.isArray(reply.applied) ? reply.applied : Object.keys(payload);
      app.outputsFormDirty = false;
      app.importedSecretPresent = false;
      app.sig.outputs = '';
      app.sig.schedules = '';
      app.sig.sources = '';
      app.sig.programs = '';
      await refreshAll();
      toast(`Configuration imported: ${applied.join(', ')}.`, 'ok');
    }).catch((err) => {
      toast(`Import failed — ${err.message}.`, 'error');
    }).finally(() => {
      input.value = '';
    });
  }

  async function downloadSystemLogs() {
    closeMenus();
    try {
      const [snmp, workers, channelsRes, sourcesRes, programsRes, schedulesRes] = await Promise.all([
        fetchJson('/api/snmp'),
        fetchJson('/api/workers'),
        fetchJson('/api/channels'),
        fetchJson('/api/sources'),
        fetchJson('/api/programs'),
        fetchJson('/api/schedules'),
      ]);
      const doc = {
        format: 'opencapture-stream/system-log@1',
        captured_at: new Date().toISOString(),
        product: 'OpenCapture Stream',
        version: app.version || '0.1.0',
        endpoint: location.host,
        workers: { active: workers.active, total: workers.total, rows: workers.workers },
        channels: Array.isArray(channelsRes.channels) ? channelsRes.channels : [],
        sources: Array.isArray(sourcesRes.sources) ? sourcesRes.sources : [],
        programs: Array.isArray(programsRes.programs) ? programsRes.programs : [],
        schedules: Array.isArray(schedulesRes.schedules) ? schedulesRes.schedules : [],
        snmp,
      };
      downloadJson(doc, 'opencapture-stream-system-log.json');
      toast('System log snapshot downloaded (/api/snmp, /api/workers, channels, sources, programs, schedules).', 'ok');
    } catch (err) {
      toast(`System log download failed — ${err.message}.`, 'error');
    }
  }

  function openAbout() {
    closeMenus();
    updateStaticInfo();
    openDialog('dialog-about');
  }

  function openPasswordDialog() {
    closeMenus();
    $('password-msg').textContent = '';
    $('password-old').value = '';
    $('password-new').value = '';
    $('password-username').value = app.session ? app.session.username : DEMO_USERNAME;
    openDialog('dialog-password');
    $('password-old').focus();
  }

  function handlePasswordSubmit(event) {
    event.preventDefault();
    const oldPass = $('password-old').value;
    const newPass = $('password-new').value;
    const msg = $('password-msg');
    if (!oldPass || !newPass) {
      msg.textContent = 'Enter both the old and the new password (demo only).';
      return;
    }
    if (newPass === oldPass) {
      msg.textContent = 'Choose a new password different from the old one.';
      return;
    }
    msg.textContent = '';
    $('password-old').value = '';
    $('password-new').value = '';
    closeDialog('dialog-password');
    toast('Password change simulated locally — no password backend exists in this build; the demo session is unchanged.', 'ok');
  }

  /* ---------- Command Protocol console (POST /api/command) ---------- */

  function updatePresetActive(command) {
    for (const button of $('command-presets').querySelectorAll('.preset')) {
      button.classList.toggle('active', button.dataset.command === command);
    }
  }

  async function runConsole(fromUser = false) {
    if (fromUser) app.consoleTouched = true;

    const command = $('console-command').value.trim();
    const identText = $('console-identifier').value.trim();
    const dataText = $('console-data').value.trim();
    const msg = $('console-msg');
    msg.textContent = '';
    msg.className = 'form-msg';

    let identifier = null;
    if (identText !== '') {
      try {
        identifier = JSON.parse(identText);
      } catch (_) {
        identifier = identText;
      }
    }

    let data = null;
    if (dataText !== '') {
      try {
        data = JSON.parse(dataText);
      } catch (err) {
        msg.textContent = `Data is not valid JSON: ${err.message}`;
        msg.className = 'form-msg bad';
        return;
      }
    }
    if (!command) {
      msg.textContent = 'Enter a command name.';
      msg.className = 'form-msg bad';
      return;
    }

    const requestFrame = { command, data, identifier };
    $('console-request').textContent = JSON.stringify(requestFrame, null, 2);
    updatePresetActive(command);
    $('console-hint').textContent = 'Sending to POST /api/command…';
    try {
      const reply = await fetchJson('/api/command', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(requestFrame),
      });
      const shown = reply && Array.isArray(reply.replies) ? reply.replies : reply;
      $('console-reply').textContent = JSON.stringify(shown, null, 2);
      $('console-hint').textContent = 'Reply returned by POST /api/command (src/protocol.rs). The standalone WebSocket listener is available via ocstream serve-ws <port>.';
    } catch (err) {
      const frame = { command, identifier, data: { Description: `request failed: ${err.message}` } };
      $('console-reply').textContent = JSON.stringify(frame, null, 2);
      $('console-hint').textContent = 'POST /api/command failed; no reply was received.';
    }
  }

  function buildPresets() {
    const wrap = $('command-presets');
    const list = $('command-list');
    wrap.replaceChildren(...COMMANDS.map((name) => el('button', {
      type: 'button',
      class: 'preset',
      'data-command': name,
      title: `Fill the console with ${name}`,
      text: name,
    })));
    list.replaceChildren(...COMMANDS.map((name) => el('option', { value: name })));
  }

  function applyPreset(name) {
    if (!COMMANDS.includes(name)) return;
    $('console-command').value = name;
    const preset = PRESET_DATA[name] || {};
    $('console-data').value = Object.keys(preset).length === 0 ? '{}' : JSON.stringify(preset);
    if (!$('console-identifier').value.trim()) $('console-identifier').value = 'ui-demo-1';
    runConsole(true);
  }

  /* ---------- event wiring ---------- */

  function bindEvents() {
    window.addEventListener('hashchange', applyRoute);

    // Sign In
    $('signin-form').addEventListener('submit', handleSignIn);
    for (const id of ['signin-username', 'signin-password']) {
      $(id).addEventListener('input', () => {
        $('signin-error').textContent = '';
      });
    }

    // Header menus
    $('account-button').addEventListener('click', (event) => {
      event.stopPropagation();
      toggleMenu('account-button', 'account-menu');
    });
    $('overflow-button').addEventListener('click', (event) => {
      event.stopPropagation();
      toggleMenu('overflow-button', 'overflow-menu');
    });
    $('menu-change-password').addEventListener('click', openPasswordDialog);
    $('menu-sign-out').addEventListener('click', signOut);
    $('menu-export').addEventListener('click', exportConfiguration);
    $('menu-import').addEventListener('click', () => {
      closeMenus();
      const input = $('import-file');
      input.value = '';
      input.click();
    });
    $('menu-settings').addEventListener('click', openSettings);
    $('menu-logs').addEventListener('click', downloadSystemLogs);
    $('menu-about').addEventListener('click', openAbout);
    $('menu-upload-assets').addEventListener('click', openAssetsDialog);
    $('import-file').addEventListener('change', handleImportFile);

    document.addEventListener('click', (event) => {
      const closer = event.target.closest('[data-close-dialog]');
      if (closer) {
        const dialog = closer.closest('dialog');
        if (dialog) dialog.close();
        return;
      }
      if (!event.target.closest('.menu-wrap')) closeMenus();
    });

    for (const dialog of document.querySelectorAll('dialog.modal')) {
      dialog.addEventListener('click', (event) => {
        if (event.target === dialog) dialog.close();
      });
    }
    $('dialog-channel').addEventListener('close', () => {
      $('channel-dialog-msg').textContent = '';
    });

    document.addEventListener('keydown', (event) => {
      if (event.key !== 'Escape') return;
      closeMenus();
      const anyDialogOpen = Boolean(document.querySelector('dialog.modal[open]'));
      if (!anyDialogOpen && !$('console-drawer').hidden) closeConsole();
    });

    // Console drawer
    $('nav-console').addEventListener('click', openConsole);
    $('footer-console').addEventListener('click', openConsole);
    $('console-close').addEventListener('click', closeConsole);
    $('console-backdrop').addEventListener('click', closeConsole);

    // Channels
    $('channel-add-button').addEventListener('click', () => openChannelDialog('create'));
    $('channel-configure-button').addEventListener('click', () => openChannelDialog('create'));
    $('channel-empty-configure').addEventListener('click', () => openChannelDialog('create'));
    $('channel-list').addEventListener('click', (event) => {
      const item = event.target.closest('[data-channel-id]');
      if (!item) return;
      selectChannel(Number(item.dataset.channelId));
    });
    for (const [id, action] of [['action-start', 'start'], ['action-stop', 'stop'], ['action-complete', 'complete']]) {
      $(id).addEventListener('click', () => {
        if (app.selectedChannel !== null) channelAction(app.selectedChannel, action);
      });
    }
    $('detail-edit').addEventListener('click', () => {
      const channel = findChannel(app.selectedChannel);
      if (channel) openChannelDialog('edit', channel);
    });
    $('detail-schedule').addEventListener('click', openScheduleDialog);
    $('channel-program-configure').addEventListener('click', () => {
      const channel = findChannel(app.selectedChannel);
      if (channel) openChannelDialog('edit', channel);
    });
    $('channel-program-schedule').addEventListener('click', openScheduleDialog);
    $('channel-package-preview').addEventListener('click', previewOutputTarget);
    $('channel-dialog-form').addEventListener('submit', handleChannelDialogSubmit);
    document.querySelector('#channel-detail .tabs').addEventListener('click', (event) => {
      const tab = event.target.closest('[data-channel-tab]');
      if (tab) selectChannelTab(tab.dataset.channelTab);
    });
    wireTablist(document.querySelector('#channel-detail .tabs'), '[data-channel-tab]', (tab) => selectChannelTab(tab.dataset.channelTab));

    // Sources
    $('source-add-button').addEventListener('click', startNewSource);
    $('source-form').addEventListener('submit', handleSourceSubmit);
    $('source-cancel').addEventListener('click', startNewSource);
    $('source-list').addEventListener('click', (event) => {
      const item = event.target.closest('[data-source-id]');
      if (item) selectSource(Number(item.dataset.sourceId));
    });
    $('source-stats-button').addEventListener('click', showSourceStatistics);
    $('source-edit-button').addEventListener('click', () => {
      const source = app.sources.find((item) => item && item.id === app.selectedSource);
      if (source) startEditSource(source);
    });
    $('source-remove-button').addEventListener('click', deleteSelectedSource);
    $('source-audio-add').addEventListener('click', () => addSourceTrack('audio_tracks'));
    $('source-text-add').addEventListener('click', () => addSourceTrack('text_tracks'));

    // Programs
    $('program-add-button').addEventListener('click', startNewProgram);
    $('program-form').addEventListener('submit', handleProgramSubmit);
    $('program-cancel').addEventListener('click', startNewProgram);
    $('program-list').addEventListener('click', (event) => {
      const item = event.target.closest('[data-program-id]');
      if (item) selectProgram(Number(item.dataset.programId));
    });
    $('program-edit-button').addEventListener('click', () => {
      const program = app.programs.find((item) => item && item.id === app.selectedProgram);
      if (program) startEditProgram(program);
    });
    $('program-remove-button').addEventListener('click', deleteSelectedProgram);
    $('program-browse-assets').addEventListener('click', openAssetsDialog);

    // Encoders
    $('encoder-list').addEventListener('click', (event) => {
      const item = event.target.closest('[data-encoder-id]');
      if (item) selectEncoder(Number(item.dataset.encoderId));
    });
    $('encoder-add-button').addEventListener('click', () => openChannelDialog('create'));
    $('encoder-add-stream').addEventListener('click', () => openChannelDialog('create'));
    $('encoder-custom-stream').addEventListener('click', () => openChannelDialog('create'));

    // Assets dialog
    $('asset-form').addEventListener('submit', handleAssetUpload);

    // Schedule + event dialogs
    $('calendar-prev').addEventListener('click', () => shiftCalendarMonth(-1));
    $('calendar-next').addEventListener('click', () => shiftCalendarMonth(1));
    $('schedule-event-add').addEventListener('click', openEventDialog);
    $('schedule-form').addEventListener('submit', handleScheduleSubmit);
    $('event-save').addEventListener('click', handleEventSave);
    $('schedule-date').addEventListener('change', () => {
      const value = $('schedule-date').value;
      if (value) {
        app.selectedScheduleDate = value;
        const parts = value.split('-').map(Number);
        if (parts.length === 3 && parts.every(Number.isFinite)) app.calendarMonth = new Date(parts[0], parts[1] - 1, 1);
        renderCalendar();
      }
    });

    // Packages / outputs form
    $('outputs-form').addEventListener('submit', (event) => {
      event.preventDefault();
      saveOutputs();
    });
    $('outputs-validate').addEventListener('click', () => validateOutputsForm(true));
    $('outputs-preview-button').addEventListener('click', previewOutputTarget);
    $('outputs-reset').addEventListener('click', resetOutputsForm);
    for (const id of ['output-mode', 'output-bucket', 'output-endpoint', 'output-access-key', 'output-secret']) {
      const handler = () => {
        app.outputsFormDirty = true;
        $('outputs-form-msg').textContent = '';
        $('outputs-form-msg').className = 'form-msg';
      };
      $(id).addEventListener('input', handler);
      $(id).addEventListener('change', handler);
    }

    // Settings dialog
    document.querySelector('.settings-tabs').addEventListener('click', (event) => {
      const tab = event.target.closest('[data-settings-tab]');
      if (tab) selectSettingsTab(tab.dataset.settingsTab);
    });
    wireTablist(document.querySelector('.settings-tabs'), '[data-settings-tab]', (tab) => selectSettingsTab(tab.dataset.settingsTab));
    $('settings-save').addEventListener('click', handleSettingsSave);
    $('settings-resource-add').addEventListener('click', handleResourceAdd);
    $('settings-social-add').addEventListener('click', handleSocialAdd);
    $('settings-audio-add').addEventListener('click', handleAudioAdd);
    $('settings-resource-browse').addEventListener('click', openAssetsDialog);
    $('settings-open-console').addEventListener('click', () => {
      closeDialog('dialog-settings');
      openConsole();
    });
    $('settings-open-snmp-screen').addEventListener('click', () => {
      closeDialog('dialog-settings');
      location.hash = '#/live/snmp';
    });

    // Change Password (demo)
    $('password-form').addEventListener('submit', handlePasswordSubmit);

    // Console form
    $('command-presets').addEventListener('click', (event) => {
      const button = event.target.closest('button[data-command]');
      if (button) applyPreset(button.dataset.command);
    });
    $('console-form').addEventListener('submit', (event) => {
      event.preventDefault();
      runConsole(true);
    });
    $('console-command').addEventListener('input', () => {
      app.consoleTouched = true;
      updatePresetActive($('console-command').value.trim());
    });
    $('console-data').addEventListener('input', () => {
      app.consoleTouched = true;
    });

    document.addEventListener('visibilitychange', () => {
      if (!document.hidden && app.session) refreshAll();
    });
  }

  function init() {
    buildPresets();
    bindEvents();
    app.calendarMonth = new Date(new Date().getFullYear(), new Date().getMonth(), 1);
    app.session = loadSession();
    loadIdentity();
    runConsole(false);
    applyRoute();
    setInterval(() => {
      if (app.session && !document.hidden) refreshAll();
    }, REFRESH_MS);
    if (app.session) refreshAll();
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
