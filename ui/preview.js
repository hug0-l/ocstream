/* OpenCapture Stream — standalone HLS / MPEG-DASH preview pages.
 * Same-origin only: the manifest comes from ?stream=<same-origin path>.
 * No external player libraries, no external network resources. When the
 * browser has no native HLS/DASH playback the page falls back to fetching and
 * showing the manifest text with a clear message.
 */
(() => {
  'use strict';

  const kind = document.body.dataset.previewKind === 'dash' ? 'dash' : 'hls';
  const video = document.getElementById(kind === 'dash' ? 'dash-player' : 'hls-player');
  const statusEl = document.getElementById('preview-status');
  const stateEl = document.getElementById('preview-state');
  const streamEl = document.getElementById('preview-stream');
  const fallbackEl = document.getElementById('preview-fallback');
  const manifestEl = document.getElementById('preview-manifest');
  const reloadBtn = document.getElementById('preview-reload');
  const openLink = document.getElementById('preview-open');
  const defaultFallback = fallbackEl ? fallbackEl.textContent : '';

  const config = kind === 'dash'
    ? {
        mime: 'application/dash+xml',
        marker: '<MPD',
        example: '?stream=/packages/<id>/manifest.mpd',
        label: 'MPEG-DASH',
      }
    : {
        mime: 'application/vnd.apple.mpegurl',
        marker: '#EXTM3U',
        example: '?stream=/packages/<id>/index.m3u8',
        label: 'HLS',
      };

  function setStatus(text, tone) {
    if (!statusEl) return;
    statusEl.textContent = text;
    statusEl.className = `preview-status${tone ? ` is-${tone}` : ''}`;
  }

  function setState(text, tone) {
    if (!stateEl) return;
    stateEl.textContent = text;
    stateEl.className = `preview-pill${tone ? ` is-${tone}` : ''}`;
  }

  function setFallback(text) {
    if (!fallbackEl) return;
    fallbackEl.hidden = !text;
    fallbackEl.textContent = text || defaultFallback;
  }

  /* Only same-origin absolute paths are accepted as a stream parameter. */
  function safeStreamPath(raw) {
    const value = (raw || '').trim();
    if (!value) return '';
    if (!value.startsWith('/') || value.startsWith('//')) return '';
    if (/[\s\u0000-\u001f\u007f\\]/.test(value)) return '';
    if (value.includes('..')) return '';
    return value;
  }

  function nativePlaybackSupported() {
    if (!video || typeof video.canPlayType !== 'function') return false;
    return video.canPlayType(config.mime) !== '' || video.canPlayType('application/x-mpegURL') !== '';
  }

  async function load() {
    const params = new URLSearchParams(location.search);
    const raw = params.get('stream') || '';
    if (manifestEl) {
      manifestEl.hidden = true;
      manifestEl.textContent = '';
    }
    if (video) video.removeAttribute('src');
    if (openLink) openLink.hidden = true;

    if (!raw.trim()) {
      if (streamEl) streamEl.textContent = '—';
      setStatus(`No ?stream= parameter given. Append ${config.example}.`, 'bad');
      setState('no stream', 'bad');
      setFallback(defaultFallback);
      return;
    }
    const stream = safeStreamPath(raw);
    if (!stream) {
      if (streamEl) streamEl.textContent = raw;
      setStatus('Rejected stream: only same-origin paths starting with "/" are allowed.', 'bad');
      setState('rejected', 'bad');
      setFallback('The preview page only loads same-origin manifests (for example /packages/1/index.m3u8). External URLs are not requested.');
      return;
    }
    if (streamEl) streamEl.textContent = stream;
    if (openLink) {
      openLink.href = stream;
      openLink.hidden = false;
    }
    setStatus(`Loading ${config.label} manifest ${stream}…`, '');
    setState('loading', '');

    let manifestText = '';
    let fetched = false;
    try {
      const response = await fetch(stream, { cache: 'no-store' });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      manifestText = await response.text();
      fetched = true;
    } catch (err) {
      setStatus(`Manifest fetch failed: ${err.message || err}`, 'bad');
      setState('unavailable', 'bad');
      setFallback(`Could not load ${stream}. Materialize the package first, or check the ?stream= path.`);
      return;
    }

    if (manifestEl) {
      manifestEl.hidden = false;
      manifestEl.textContent = manifestText.length > 6000 ? `${manifestText.slice(0, 6000)}\n…` : manifestText;
    }
    if (!manifestText.includes(config.marker)) {
      setStatus(`Fetched ${stream}, but it does not look like a ${config.label} manifest (missing ${config.marker}).`, 'bad');
      setState('unexpected format', 'bad');
      setFallback(`The fetched document is not a ${config.label} manifest. A ${config.label} manifest must contain ${config.marker}.`);
      return;
    }

    if (!video) {
      setStatus('Manifest fetched, but the video element is missing.', 'bad');
      setState('fetched', '');
      return;
    }

    if (!nativePlaybackSupported()) {
      setStatus(`Manifest fetched (${manifestText.length} bytes). Native ${config.label} playback is not available in this browser; showing the manifest instead.`, 'ok');
      setState('manifest ready', 'ok');
      setFallback(`This browser cannot play ${config.label} natively. The manifest was fetched successfully and is shown below; use a browser or player with native ${config.label} support for live playback.`);
      return;
    }

    video.src = stream;
    try {
      await video.play();
    } catch (_) {
      // Autoplay may be blocked; the controls remain usable.
    }
    setStatus(`${config.label} manifest loaded into the native player (${manifestText.length} bytes).`, 'ok');
    setState('playable', 'ok');
    setFallback(`If playback does not start, confirm the manifest segments exist and press play on the video element. ${fetched ? '' : ''}`);
    video.addEventListener('error', () => {
      setStatus(`Playback error while loading ${stream}. The manifest was fetched; segments may be placeholders.`, 'bad');
      setState('playback error', 'bad');
    }, { once: true });
  }

  if (reloadBtn) reloadBtn.addEventListener('click', load);
  load();
})();
