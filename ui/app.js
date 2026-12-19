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
    'RemoveChannel',
    'DescribeChannel',
    'RequestChannelPreview',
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
    AddChannel: { Name: 'Studio C', Source: 'sdi://3' },
    RemoveChannel: { value: 1 },
    DescribeChannel: {},
    RequestChannelPreview: { value: 1 },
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
    online: null,
    refreshing: false,
    pendingRefresh: false,
    sig: { channels: '', workers: '', outputs: '', snmp: '' },
    lastUpdated: null,
    consoleTouched: false,
    calendarMonth: null,
    channelDialogMode: 'create',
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

      const [channelsRes, workersRes, outputsRes, snmpRes] = await Promise.allSettled([
        fetchJson('/api/channels'),
        fetchJson('/api/workers'),
        fetchJson('/api/outputs/config'),
        fetchJson('/api/snmp'),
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

      const snmpAbsent = snmpRes.status === 'rejected' && snmpRes.reason && snmpRes.reason.status === 404;
      const reachable = channelsRes.status === 'fulfilled' || workersRes.status === 'fulfilled' || outputsRes.status === 'fulfilled' || snmpAbsent || snmpRes.status === 'fulfilled';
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
    renderWorkers();
    renderOutputs();
    renderSnmp();
    updateStaticInfo();
    $('last-updated').textContent = app.lastUpdated ? `Updated ${formatTime(app.lastUpdated)}` : 'Updated —';
    if (!app.consoleTouched) runConsole(false);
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
      showChannelEmpty('No channels yet', 'Use Configure Channel to create the first channel. Only Name and Source are stored in this build.', true);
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
        note.textContent = `Output package (read-only from GET /api/outputs/config): mode ${display(o.mode)}, bucket ${display(o.bucket)}, endpoint ${display(o.endpoint)}. New channels use this configured package.`;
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

  function openChannelDialog(mode, channel) {
    closeMenus();
    app.channelDialogMode = mode;
    const name = $('channel-dialog-name');
    const source = $('channel-dialog-source');
    const save = $('channel-dialog-save');
    const note = $('channel-dialog-note');
    $('channel-dialog-msg').textContent = '';
    $('channel-dialog-msg').className = 'form-msg bad';
    if (mode === 'view' && channel) {
      name.value = String(channel.name ?? '');
      source.value = String(channel.source ?? '');
      name.disabled = true;
      source.disabled = true;
      save.disabled = true;
      note.textContent = `Read-only view of channel #${channel.id}. Updating a channel is not available in this build (no update route); lifecycle actions and creation are wired to the REST API.`;
    } else {
      app.channelDialogMode = 'create';
      name.value = '';
      source.value = '';
      name.disabled = false;
      source.disabled = false;
      save.disabled = false;
      note.textContent = 'Create a channel with Name and Source. Only Name and Source are stored in this build; the remaining fields mirror the planned layout and are disabled.';
    }
    updateChannelDialogOutputs();
    openDialog('dialog-channel');
    if (app.channelDialogMode === 'create') name.focus();
    else save.focus();
  }

  async function handleChannelDialogSubmit(event) {
    event.preventDefault();
    if (app.channelDialogMode !== 'create') return;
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
    save.disabled = true;
    const label = save.textContent;
    save.textContent = 'Saving…';
    try {
      const reply = await fetchJson('/api/channels', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name, source }),
      });
      const state = reply && reply.channel && reply.channel.state ? reply.channel.state : 'Waiting';
      if (reply && Number.isInteger(reply.id)) {
        app.selectedChannel = reply.id;
        app.channelActionMsg = null;
      }
      closeDialog('dialog-channel');
      toast(`Channel #${reply.id} created in ${state}.`, 'ok');
      await refreshAll();
    } catch (err) {
      msg.textContent = `Create failed: ${err.message}`;
      toast(`Create channel failed — ${err.message}`, 'error');
    } finally {
      save.disabled = false;
      save.textContent = label;
    }
  }

  /* ---------- Schedule dialogs (placeholders) ---------- */

  function openScheduleDialog() {
    if (!app.calendarMonth) {
      const now = new Date();
      app.calendarMonth = new Date(now.getFullYear(), now.getMonth(), 1);
    }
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
    const today = new Date();
    for (let i = 0; i < 42; i += 1) {
      const date = new Date(year, month, 1 - startWeekday + i);
      const classes = ['cal-day'];
      if (date.getMonth() !== month) classes.push('is-outside');
      if (date.getFullYear() === today.getFullYear() && date.getMonth() === today.getMonth() && date.getDate() === today.getDate()) classes.push('is-today');
      cells.push(el('span', {
        class: classes.join(' '),
        role: 'gridcell',
        text: String(date.getDate()),
        'aria-label': date.toDateString(),
      }));
    }
    grid.replaceChildren(...cells);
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
      msg.textContent = 'Validation passed — endpoint, bucket, keys and mode satisfy the local rules (outputs.rs).';
      msg.className = 'form-msg ok';
      if (showToast) toast('Package validated locally (demo) — no output update endpoint exists; server configuration unchanged.', 'ok');
      return true;
    }
    msg.textContent = `Validation failed: ${errors.join('; ')}.`;
    msg.className = 'form-msg bad';
    if (showToast) toast('Package validation failed — see the form message.', 'error');
    return false;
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
      const [channelsRes, outputsRes] = await Promise.all([fetchJson('/api/channels'), fetchJson('/api/outputs/config')]);
      const doc = {
        format: 'opencapture-stream/configuration@1',
        product: 'OpenCapture Stream',
        version: app.version || '0.1.0',
        exported_at: new Date().toISOString(),
        channels: Array.isArray(channelsRes.channels) ? channelsRes.channels : [],
        outputs: outputsRes.outputs && typeof outputsRes.outputs === 'object' ? outputsRes.outputs : {},
      };
      downloadJson(doc, 'opencapture-stream-config.json');
      toast(`Exported configuration: ${doc.channels.length} channel(s) and outputs.`, 'ok');
    } catch (err) {
      toast(`Export failed — ${err.message}`, 'error');
    }
  }

  function handleImportFile(event) {
    const input = event.target;
    const file = input.files && input.files[0];
    if (!file) return;
    file.text().then((text) => {
      let doc;
      try {
        doc = JSON.parse(text);
      } catch (err) {
        throw new Error(`not valid JSON (${err.message})`);
      }
      if (!doc || typeof doc !== 'object' || Array.isArray(doc)) throw new Error('expected a JSON object');
      if (doc.channels !== undefined && !Array.isArray(doc.channels)) throw new Error("'channels' must be an array");
      if (doc.outputs !== undefined && (!doc.outputs || typeof doc.outputs !== 'object' || Array.isArray(doc.outputs))) throw new Error("'outputs' must be an object");
      if (doc.channels === undefined && doc.outputs === undefined) throw new Error("expected 'channels' and/or 'outputs'");
      const channelCount = Array.isArray(doc.channels) ? doc.channels.length : 0;
      let appliedOutputs = false;
      if (doc.outputs) {
        const imported = {
          mode: doc.outputs.mode === 'deploy' ? 'deploy' : doc.outputs.mode === 'push' ? 'push' : 'push',
          bucket: typeof doc.outputs.bucket === 'string' ? doc.outputs.bucket : '',
          endpoint: typeof doc.outputs.endpoint === 'string' ? doc.outputs.endpoint : '',
          access_key: typeof doc.outputs.access_key === 'string' ? doc.outputs.access_key : '',
        };
        fillOutputsForm(imported);
        app.importedSecretPresent = typeof doc.outputs.secret_key === 'string' && doc.outputs.secret_key.trim() !== '';
        app.outputsFormDirty = true;
        appliedOutputs = true;
        const msg = $('outputs-form-msg');
        msg.textContent = 'Imported configuration loaded into this editor (demo). Not sent to the server; no import endpoint exists in this build.';
        msg.className = 'form-msg';
      }
      return { channelCount, appliedOutputs };
    }).then(({ channelCount, appliedOutputs }) => {
      const parts = [];
      if (channelCount) parts.push(`${channelCount} channel(s) parsed (live channels unchanged)`);
      if (appliedOutputs) parts.push('outputs pre-filled into the Packages editor for review');
      toast(`Import demo: ${parts.join('; ') || 'configuration parsed'} — server state unchanged.`, 'ok');
    }).catch((err) => {
      toast(`Import failed — ${err.message}.`, 'error');
    }).finally(() => {
      input.value = '';
    });
  }

  async function downloadSystemLogs() {
    closeMenus();
    try {
      const [snmp, workers] = await Promise.all([fetchJson('/api/snmp'), fetchJson('/api/workers')]);
      const doc = {
        format: 'opencapture-stream/system-log@1',
        captured_at: new Date().toISOString(),
        product: 'OpenCapture Stream',
        version: app.version || '0.1.0',
        endpoint: location.host,
        workers: { active: workers.active, total: workers.total },
        snmp,
      };
      downloadJson(doc, 'opencapture-stream-system-log.json');
      toast('System log placeholder downloaded (diagnostic snapshot from /api/snmp; no log file backend in this build).', 'ok');
    } catch (err) {
      toast(`System log placeholder unavailable — ${err.message}. No log file backend exists in this build.`, 'error');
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

  /* ---------- Command Protocol console (client-side simulation) ---------- */

  function asObject(value) {
    return value && typeof value === 'object' && !Array.isArray(value) ? value : {};
  }

  function strField(obj, keys) {
    for (const key of keys) {
      if (typeof obj[key] === 'string') return obj[key];
    }
    return undefined;
  }

  function valueId(obj) {
    const value = obj.value;
    if (typeof value === 'number' && Number.isInteger(value) && value >= 0 && value <= 0xFFFFFFFF) return value;
    if (typeof value === 'string' && /^\d+$/.test(value)) {
      const parsed = Number(value);
      if (Number.isInteger(parsed) && parsed <= 0xFFFFFFFF) return parsed;
    }
    return null;
  }

  function simulateReply(command, rawData, identifier) {
    const data = asObject(rawData);
    const reply = (payload) => ({ command, identifier, data: payload });
    const error = (description) => reply({ Description: description });
    const channels = Array.isArray(app.channels) ? app.channels : [];

    switch (command) {
      case 'GetLiveStreamVersion':
      case 'GetLiveSourceVersion':
        return {
          frame: reply({ value: app.version || '0.1.0' }),
          note: 'The version value mirrors GET /api/version and the GetLiveStreamVersion handler in src/protocol.rs.',
        };
      case 'Authenticate': {
        const name = (strField(data, ['Name', 'Username', 'name']) || '').trim();
        const pass = strField(data, ['Password', 'password']) || '';
        return {
          frame: name && pass ? reply({ value: ADMIN_USER_ID }) : error('invalid credentials'),
          note: 'Demo credential check only — no token is issued and the REST API is unauthenticated in this build.',
        };
      }
      case 'GetUser':
        return {
          frame: reply({ Identifier: ADMIN_USER_ID, Name: 'admin', Username: 'admin' }),
          note: '',
        };
      case 'GetChannels':
      case 'SubscribeChannels':
        return {
          frame: reply({ Channels: channels }),
          note: `Channels come from the latest GET /api/channels snapshot (${channels.length}).`,
        };
      case 'GetChannel':
      case 'SyncAndGetChannel': {
        const id = valueId(data);
        if (id === null) return { frame: error('channel id is required'), note: 'Provide data like {"value": 1}.' };
        const found = channels.find((channel) => channel && channel.id === id);
        return {
          frame: found ? reply(found) : error('channel not found'),
          note: 'Resolved against the latest channel snapshot.',
        };
      }
      case 'AddChannel': {
        const name = strField(data, ['Name', 'name']) || '';
        const source = (strField(data, ['Source', 'source', 'Description']) || '').trim() || 'default';
        if (!name.trim()) {
          return { frame: error('channel name must not be empty'), note: 'Provide a non-empty Name, for example {"Name": "Studio C", "Source": "sdi://3"}.' };
        }
        const nextId = channels.reduce((max, channel) => Math.max(max, Number(channel && channel.id) || 0), 0) + 1;
        return {
          frame: reply({ value: String(nextId) }),
          note: `Simulation only: “${name.trim()}” (${source}) is not created on the server. Use the Channels screen for that.`,
        };
      }
      case 'RemoveChannel': {
        const id = valueId(data);
        if (id === null) return { frame: error('channel id is required'), note: 'Provide data like {"value": 1}.' };
        const exists = channels.some((channel) => channel && channel.id === id);
        return {
          frame: exists ? reply({ value: String(id) }) : error(`channel ${id} not found`),
          note: 'Simulation only: nothing is removed on the server.',
        };
      }
      case 'DescribeChannel':
        return {
          frame: reply({ Name: '', Description: '', Parameters: [], ParameterSelections: [], Categories: [] }),
          note: '',
        };
      case 'RequestChannelPreview':
        return {
          frame: reply({ ok: true }),
          note: 'Simulation only: no preview is requested.',
        };
      default:
        return {
          frame: error(`unknown command '${command}'`),
          note: 'Pick a documented command above or type any name to inspect the error envelope.',
        };
    }
  }

  function updatePresetActive(command) {
    for (const button of $('command-presets').querySelectorAll('.preset')) {
      button.classList.toggle('active', button.dataset.command === command);
    }
  }

  function runConsole(fromUser = false) {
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

    const requestFrame = { command, data, identifier };
    const { frame, note } = simulateReply(command, data, identifier);

    $('console-request').textContent = JSON.stringify(requestFrame, null, 2);
    $('console-reply').textContent = JSON.stringify(frame, null, 2);
    updatePresetActive(command);

    const snapshotNote = app.channelsLoaded
      ? ''
      : ' Channel snapshot is not loaded yet, so channel commands behave as if no channels exist.';
    $('console-hint').textContent = `Simulated locally — no WebSocket frame was sent.${note ? ' ' + note : ''}${snapshotNote}`;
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
    $('menu-settings').addEventListener('click', () => {
      closeMenus();
      selectSettingsTab('network');
      openDialog('dialog-settings');
    });
    $('menu-logs').addEventListener('click', downloadSystemLogs);
    $('menu-about').addEventListener('click', openAbout);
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
      if (channel) openChannelDialog('view', channel);
    });
    $('detail-schedule').addEventListener('click', openScheduleDialog);
    $('channel-dialog-form').addEventListener('submit', handleChannelDialogSubmit);
    document.querySelector('#channel-detail .tabs').addEventListener('click', (event) => {
      const tab = event.target.closest('[data-channel-tab]');
      if (tab) selectChannelTab(tab.dataset.channelTab);
    });
    wireTablist(document.querySelector('#channel-detail .tabs'), '[data-channel-tab]', (tab) => selectChannelTab(tab.dataset.channelTab));

    // Schedule + event dialogs
    $('calendar-prev').addEventListener('click', () => shiftCalendarMonth(-1));
    $('calendar-next').addEventListener('click', () => shiftCalendarMonth(1));
    $('schedule-event-add').addEventListener('click', () => openDialog('dialog-channel-event'));

    // Packages / outputs form
    $('outputs-form').addEventListener('submit', (event) => {
      event.preventDefault();
      validateOutputsForm(true);
    });
    $('outputs-validate').addEventListener('click', () => validateOutputsForm(false));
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
    $('settings-save').addEventListener('click', () => {
      closeDialog('dialog-settings');
      toast('Settings are read-only in this build — nothing was saved.', 'info');
    });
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
    $('console-command').addEventListener('input', () => updatePresetActive($('console-command').value.trim()));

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
