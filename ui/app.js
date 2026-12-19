/* OpenCapture Stream — control room behaviour.
 * Vanilla JS, same-origin fetch only. No external requests, no frameworks.
 * All dynamic values are rendered with textContent / DOM nodes, never innerHTML.
 */
(() => {
  'use strict';

  const REFRESH_MS = 1500;
  const FETCH_TIMEOUT_MS = 4500;
  const ADMIN_USER_ID = '00000000-0000-4000-8000-00000000000a';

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
    channels: [],
    channelsLoaded: false,
    channelError: '',
    workers: { workers: [], active: 0, total: 0 },
    workersLoaded: false,
    workersError: '',
    outputs: null,
    outputsLoaded: false,
    outputsError: '',
    snmp: null,
    snmpState: 'loading',
    snmpError: '',
    online: null,
    refreshing: false,
    pendingRefresh: false,
    busy: new Set(),
    sig: { channels: '', workers: '', outputs: '', snmp: '' },
    lastUpdated: null,
    consoleTouched: false,
  };

  const $ = (id) => document.getElementById(id);

  /* ---------- tiny DOM helper (no innerHTML) ---------- */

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
    }, 3600);
  }

  /* ---------- identity + polling ---------- */

  async function loadIdentity() {
    if (app.identityLoaded) return;
    try {
      const [health, version] = await Promise.all([fetchJson('/health'), fetchJson('/api/version')]);
      if (health && typeof health.service === 'string') app.service = health.service;
      if (version && typeof version.version === 'string') app.version = version.version;
      app.identityLoaded = true;
      $('service-name').textContent = app.service || 'OpenCapture Stream Service';
      $('version-pill').textContent = `v${app.version || '0.0.0'}`;
      $('version-pill').title = `${(version && version.name) || 'OpenCapture Stream'} ${app.version || ''}`.trim();
    } catch (_) {
      // Keep the static own-brand defaults in the header; the next poll retries.
    }
  }

  async function refreshAll(manual = false) {
    if (app.refreshing) {
      app.pendingRefresh = true;
      return;
    }
    app.refreshing = true;
    if (manual) $('refresh-button').disabled = true;
    try {
      if (!app.identityLoaded) await loadIdentity();

      const [channelsRes, workersRes, outputsRes, snmpRes] = await Promise.allSettled([
        fetchJson('/api/channels'),
        fetchJson('/api/workers'),
        fetchJson('/api/outputs/config'),
        fetchJson('/api/snmp'),
      ]);

      // Channels
      if (channelsRes.status === 'fulfilled' && channelsRes.value && Array.isArray(channelsRes.value.channels)) {
        app.channels = channelsRes.value.channels;
        app.channelsLoaded = true;
        app.channelError = '';
      } else {
        app.channelsLoaded = false;
        app.channelError = errorMessage(channelsRes.status === 'rejected' ? channelsRes.reason : null);
      }

      // Workers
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

      // Outputs
      if (outputsRes.status === 'fulfilled' && outputsRes.value && outputsRes.value.outputs && typeof outputsRes.value.outputs === 'object') {
        app.outputs = outputsRes.value.outputs;
        app.outputsLoaded = true;
        app.outputsError = '';
      } else {
        app.outputsLoaded = false;
        app.outputsError = errorMessage(outputsRes.status === 'rejected' ? outputsRes.reason : null);
      }

      // SNMP (optional route: 404 means this server does not expose it)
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
    } finally {
      app.refreshing = false;
      if (manual) $('refresh-button').disabled = false;
      if (app.pendingRefresh) {
        app.pendingRefresh = false;
        refreshAll(false);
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
  }

  /* ---------- Channels panel ---------- */

  function renderChannels(force = false) {
    const busySig = Array.from(app.busy).sort().join(',');
    const sig = JSON.stringify({
      loaded: app.channelsLoaded,
      error: app.channelError,
      busy: busySig,
      channels: app.channels,
    });
    if (!force && sig === app.sig.channels) return;
    app.sig.channels = sig;

    $('channel-count').textContent = app.channelsLoaded
      ? `${app.channels.length} ${app.channels.length === 1 ? 'channel' : 'channels'}`
      : 'unavailable';

    const tbody = $('channel-rows');
    if (!app.channelsLoaded) {
      tbody.replaceChildren(el('tr', { class: 'empty-row' },
        el('td', { colspan: '6' },
          el('strong', { text: 'Channels unavailable' }),
          app.channelError || 'The service did not answer. Retrying every 1.5 s.')));
      return;
    }
    if (app.channels.length === 0) {
      tbody.replaceChildren(el('tr', { class: 'empty-row' },
        el('td', { colspan: '6' },
          el('strong', { text: 'No channels yet' }),
          'Create one above, then drive it through Waiting → Recording → Pending → Complete.')));
      return;
    }
    tbody.replaceChildren(...app.channels.map((channel) => channelRow(channel, app.busy.has(channel.id))));
  }

  function channelRow(channel, busy) {
    const id = channel.id;
    const state = typeof channel.state === 'string' ? channel.state : 'Unknown';
    const stateClass = STATE_CLASSES[state] || 'waiting';
    const workers = channel.workers && typeof channel.workers === 'object' ? channel.workers : {};
    const chips = WORKER_KINDS.map(([key, label]) => {
      const on = Boolean(workers[key]);
      return el('span', {
        class: `chip ${on ? 'on' : 'off'}`,
        title: `${label} worker ${on ? 'running' : 'stopped'}`,
      }, el('i', { 'aria-hidden': 'true' }), label, ' ', el('b', { text: on ? 'on' : 'off' }));
    });
    const next = NEXT_ACTION[state];
    const actions = [['start', 'Start'], ['stop', 'Stop'], ['complete', 'Complete']].map(([action, label]) => {
      const isNext = next === action;
      return el('button', {
        type: 'button',
        class: `btn btn-sm btn-${action}`,
        'data-id': String(id),
        'data-action': action,
        disabled: busy || !isNext,
        title: isNext ? `${label} channel #${id}` : `${label} is not available from ${state}`,
        'aria-label': `${label} channel ${id}`,
      }, label);
    });
    return el('tr', {},
      el('td', {}, el('span', { class: 'chan-id', text: `#${id}` })),
      el('td', {}, el('span', { class: 'chan-name', text: String(channel.name ?? '') })),
      el('td', {}, el('code', { class: 'chan-source', text: String(channel.source ?? '') })),
      el('td', {}, el('span', { class: `badge badge-${stateClass}`, text: state })),
      el('td', {}, el('div', { class: 'chips' }, ...chips)),
      el('td', {}, el('div', { class: 'row-actions' }, ...actions)));
  }

  async function createChannel() {
    const nameInput = $('channel-name');
    const sourceInput = $('channel-source');
    const submit = $('channel-submit');
    const msg = $('channel-form-msg');
    const name = nameInput.value.trim();
    const source = sourceInput.value.trim();

    if (!name || !source) {
      msg.textContent = !name && !source ? 'Name and source are both required.' : (!name ? 'Name is required.' : 'Source is required.');
      msg.className = 'form-msg bad';
      (name ? sourceInput : nameInput).focus();
      return;
    }

    submit.disabled = true;
    submit.textContent = 'Creating…';
    msg.textContent = '';
    msg.className = 'form-msg';
    try {
      const reply = await fetchJson('/api/channels', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name, source }),
      });
      $('channel-form').reset();
      const state = reply && reply.channel && reply.channel.state ? reply.channel.state : 'Waiting';
      msg.textContent = `Channel #${reply.id} created in ${state}.`;
      msg.className = 'form-msg ok';
      toast(`Channel #${reply.id} “${name}” created.`, 'ok');
      nameInput.focus();
      await refreshAll();
    } catch (err) {
      msg.textContent = `Create failed: ${err.message}`;
      msg.className = 'form-msg bad';
      toast(`Create channel failed — ${err.message}`, 'error');
    } finally {
      submit.disabled = false;
      submit.textContent = 'Create channel';
    }
  }

  async function channelAction(id, action) {
    if (!Number.isInteger(id) || app.busy.has(id)) return;
    app.busy.add(id);
    renderChannels(true);
    try {
      const reply = await fetchJson(`/api/channels/${id}/${action}`, { method: 'POST' });
      const state = reply && reply.state ? reply.state : 'updated';
      toast(`Channel #${id}: ${action} → ${state}`, 'ok');
    } catch (err) {
      toast(`Channel #${id}: ${action} failed — ${err.message}`, 'error');
    } finally {
      app.busy.delete(id);
      await refreshAll();
    }
  }

  /* ---------- Workers panel ---------- */

  function workerRow(row) {
    const on = Boolean(row.running);
    return el('li', { class: `worker-row ${on ? 'on' : 'off'}` },
      el('span', { class: 'worker-kind' },
        el('span', { class: 'worker-dot', 'aria-hidden': 'true' }),
        capitalize(String(row.kind || ''))),
      el('span', { class: 'worker-state', text: on ? 'running' : 'stopped' }));
  }

  function renderWorkers(force = false) {
    const sig = JSON.stringify({
      loaded: app.workersLoaded,
      error: app.workersError,
      workers: app.workers,
    });
    if (!force && sig === app.sig.workers) return;
    app.sig.workers = sig;

    const { active, total, workers } = app.workers;
    $('workers-active').textContent = app.workersLoaded ? String(active) : '—';
    $('workers-total').textContent = app.workersLoaded ? String(total) : '—';
    $('workers-idle').textContent = app.workersLoaded ? String(Math.max(0, total - active)) : '—';
    $('workers-pill').textContent = app.workersLoaded ? `${active} active / ${total} total` : 'unavailable';

    const list = $('worker-list');
    const empty = $('worker-empty');

    if (!app.workersLoaded) {
      list.replaceChildren();
      empty.hidden = false;
      empty.replaceChildren(
        el('strong', { text: 'Workers unavailable' }),
        app.workersError || 'The service did not answer. Retrying every 1.5 s.');
      return;
    }
    if (workers.length === 0) {
      list.replaceChildren();
      empty.hidden = false;
      empty.replaceChildren(
        el('strong', { text: 'No worker slots yet' }),
        'Every channel owns three slots — Program, Encode and Preview — shown here as soon as a channel exists.');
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
        el('ul', {}, ...group.rows.map(workerRow)));
    }));
  }

  /* ---------- Outputs panel ---------- */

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

  function renderOutputs(force = false) {
    const sig = JSON.stringify({ loaded: app.outputsLoaded, error: app.outputsError, outputs: app.outputs });
    if (!force && sig === app.sig.outputs) return;
    app.sig.outputs = sig;

    const kv = $('outputs-kv');
    const note = $('outputs-note');
    const pill = $('outputs-pill');

    if (!app.outputsLoaded || !app.outputs) {
      pill.textContent = 'unavailable';
      pill.className = 'pill pill-bad';
      kv.replaceChildren(el('dd', { class: 'kv-empty' }, 'Output configuration could not be loaded.'));
      note.className = 'status-line bad';
      note.textContent = app.outputsError || 'GET /api/outputs/config did not answer.';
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
    for (const [term, node] of rows) {
      frag.push(el('dt', { text: term }), el('dd', {}, node));
    }
    kv.replaceChildren(...frag);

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
  }

  /* ---------- SNMP panel ---------- */

  function renderSnmp(force = false) {
    const sig = JSON.stringify({ state: app.snmpState, error: app.snmpError, snmp: app.snmp });
    if (!force && sig === app.sig.snmp) return;
    app.sig.snmp = sig;

    const kv = $('snmp-kv');
    const note = $('snmp-note');
    const pill = $('snmp-pill');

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
    for (const [term, node] of rows) {
      frag.push(el('dt', { text: term }), el('dd', {}, node));
    }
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

  /* ---------- Command protocol console (client-side simulation) ---------- */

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
          note: 'Demo credential check only — no session or token is issued and the REST API is unauthenticated in this slice.',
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
          note: `Simulation only: “${name.trim()}” (${source}) is not created on the server. Use the New channel form for that.`,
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

  /* ---------- wiring ---------- */

  function bindEvents() {
    $('refresh-button').addEventListener('click', () => refreshAll(true));

    $('channel-form').addEventListener('submit', (event) => {
      event.preventDefault();
      createChannel();
    });

    $('channel-rows').addEventListener('click', (event) => {
      const button = event.target.closest('button[data-action]');
      if (!button || button.disabled) return;
      channelAction(Number(button.dataset.id), button.dataset.action);
    });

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
      if (!document.hidden) refreshAll();
    });
  }

  function init() {
    buildPresets();
    bindEvents();
    runConsole(false);
    refreshAll();
    setInterval(() => {
      if (!document.hidden) refreshAll();
    }, REFRESH_MS);
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
