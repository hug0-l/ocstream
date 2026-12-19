/* OpenCapture Stream — standalone HLS / MPEG-DASH preview pages.
 * Same-origin only: the manifest comes from ?stream=<same-origin path>.
 * No external player libraries or external network resources. The manifest is
 * always fetched and parsed into a summary (HLS: master variants/media
 * segments/duration; DASH: MPD type/duration/representations/segment
 * templates). When the browser has native HLS/DASH playback the manifest is
 * also loaded into the video element; otherwise the parsed details, segment
 * list and manifest text are shown with a clear fallback message.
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
  const detailsWrap = document.getElementById('preview-details-wrap');
  const detailsEl = document.getElementById('preview-details');
  const segmentsWrap = document.getElementById('preview-segments-wrap');
  const segmentsTitle = document.getElementById('preview-segments-title');
  const segmentsEl = document.getElementById('preview-segments');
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

  function formatDuration(seconds) {
    const total = Number(seconds);
    if (!Number.isFinite(total) || total <= 0) return '—';
    if (total >= 3600) {
      const hours = Math.floor(total / 3600);
      const minutes = Math.floor((total % 3600) / 60);
      const secs = Math.round(total % 60);
      return `${hours}h ${minutes}m ${secs}s`;
    }
    if (total >= 60) {
      const minutes = Math.floor(total / 60);
      const secs = Math.round(total % 60);
      return `${minutes}m ${secs}s`;
    }
    return `${Math.round(total * 10) / 10}s`;
  }

  function parseAttributeList(text) {
    const attrs = {};
    const re = /([A-Z0-9-]+)=("[^"]*"|[^,]*)/g;
    let match;
    while ((match = re.exec(text || ''))) {
      let value = match[2] || '';
      if (value.startsWith('"') && value.endsWith('"')) value = value.slice(1, -1);
      attrs[match[1]] = value;
    }
    return attrs;
  }

  function parseHls(text) {
    const result = {
      manifestType: 'media',
      variants: [],
      segments: [],
      targetDuration: '',
      endList: false,
      encrypted: false,
      totalDuration: 0,
    };
    const lines = text.split(/\r?\n/).map((line) => line.trim());
    if (lines.some((line) => line.startsWith('#EXT-X-STREAM-INF'))) {
      result.manifestType = 'master';
      let pending = null;
      for (const line of lines) {
        if (line.startsWith('#EXT-X-STREAM-INF')) {
          const attrs = parseAttributeList(line.slice(line.indexOf(':') + 1));
          pending = {
            bandwidth: attrs.BANDWIDTH || '',
            resolution: attrs.RESOLUTION || '',
            codecs: attrs.CODECS || '',
            name: attrs.NAME || '',
            url: '',
          };
        } else if (pending && line && !line.startsWith('#')) {
          pending.url = line;
          result.variants.push(pending);
          pending = null;
        }
      }
      return result;
    }
    let duration = null;
    for (const line of lines) {
      if (line.startsWith('#EXT-X-TARGETDURATION')) {
        result.targetDuration = line.slice(line.indexOf(':') + 1).trim();
      } else if (line === '#EXT-X-ENDLIST') {
        result.endList = true;
      } else if (line.startsWith('#EXT-X-KEY')) {
        if (/METHOD=(?!NONE)/.test(line)) result.encrypted = true;
      } else if (line.startsWith('#EXTINF:')) {
        const value = parseFloat(line.slice(8));
        duration = Number.isFinite(value) ? value : null;
      } else if (line && !line.startsWith('#')) {
        const segmentDuration = duration || 0;
        result.segments.push({ url: line, duration: segmentDuration });
        result.totalDuration += segmentDuration;
        duration = null;
      }
    }
    return result;
  }

  function parseDash(text) {
    const result = {
      type: '',
      duration: '',
      minBufferTime: '',
      profiles: '',
      representations: [],
      segments: [],
      error: '',
    };
    if (typeof DOMParser === 'undefined') {
      result.error = 'manifest parser unavailable';
      return result;
    }
    let doc;
    try {
      doc = new DOMParser().parseFromString(text, 'application/xml');
    } catch (err) {
      result.error = err && err.message ? err.message : 'XML parse error';
      return result;
    }
    if (!doc || doc.getElementsByTagName('parsererror').length > 0) {
      result.error = 'manifest is not well-formed XML';
      return result;
    }
    const mpd = doc.documentElement;
    if (!mpd || mpd.localName !== 'MPD') {
      result.error = 'root element is not MPD';
      return result;
    }
    result.type = mpd.getAttribute('type') || '';
    result.duration = mpd.getAttribute('mediaPresentationDuration') || '';
    result.minBufferTime = mpd.getAttribute('minBufferTime') || '';
    result.profiles = mpd.getAttribute('profiles') || '';
    const representations = doc.getElementsByTagName('Representation');
    Array.from(representations).slice(0, 24).forEach((rep, index) => {
      const id = rep.getAttribute('id') || String(index + 1);
      const bandwidth = rep.getAttribute('bandwidth') || '';
      const mimeType = rep.getAttribute('mimeType') || (rep.parentElement && rep.parentElement.getAttribute('mimeType')) || '';
      const codecs = rep.getAttribute('codecs') || (rep.parentElement && rep.parentElement.getAttribute('codecs')) || '';
      const template = rep.getElementsByTagName('SegmentTemplate')[0]
        || (rep.parentElement && rep.parentElement.getElementsByTagName('SegmentTemplate')[0])
        || null;
      const representation = {
        id,
        bandwidth,
        codecs,
        mimeType,
        width: rep.getAttribute('width') || '',
        height: rep.getAttribute('height') || '',
        template: '',
        segmentCount: 0,
        urls: [],
        kind: 'representation',
      };
      if (template) {
        const media = template.getAttribute('media') || '';
        const init = template.getAttribute('initialization') || '';
        const startNumber = Number(template.getAttribute('startNumber') || '1');
        const duration = template.getAttribute('duration') || '';
        const timescale = template.getAttribute('timescale') || '1';
        representation.template = `media ${media || '—'} · init ${init || '—'} · startNumber ${startNumber} · duration ${duration || '—'}/${timescale}`;
        const fill = (pattern, number, time) => pattern
          .replace(/\$RepresentationID\$/g, id)
          .replace(/\$Bandwidth\$/g, bandwidth || '0')
          .replace(/\$Number(?:%0(\d+)d)?\$/g, (_, width) => String(number).padStart(width ? Number(width) : 1, '0'))
          .replace(/\$Time(?:%0(\d+)d)?\$/g, (_, width) => String(time).padStart(width ? Number(width) : 1, '0'));
        if (init && media) representation.urls.push(fill(init, startNumber, 0));
        const timeline = template.getElementsByTagName('S');
        if (timeline.length > 0) {
          let time = 0;
          let count = 0;
          for (let i = 0; i < timeline.length && count < 10; i += 1) {
            const node = timeline[i];
            const t = node.getAttribute('t');
            if (t !== null) time = Number(t);
            const d = Number(node.getAttribute('d') || '0');
            const r = Number(node.getAttribute('r') || '0');
            for (let k = 0; k <= r && count < 10; k += 1) {
              if (media) representation.urls.push(fill(media, startNumber + count, time));
              time += d;
              count += 1;
            }
          }
          representation.segmentCount = count;
        } else if (media && duration) {
          const sample = 6;
          for (let i = 0; i < sample; i += 1) {
            representation.urls.push(fill(media, startNumber + i, i * Number(duration)));
          }
          representation.segmentCount = sample;
        }
        if (representation.urls.length > 0 && representation.segmentCount === 0) {
          representation.segmentCount = representation.urls.length;
        }
      }
      result.representations.push(representation);
      representation.urls.forEach((url) => {
        if (result.segments.length < 24) result.segments.push({ url, representation: id });
      });
    });
    // Minimal MPD documents without Representation elements (for example the
    // placeholder manifest) still report their Period structure.
    if (result.representations.length === 0) {
      const periods = doc.getElementsByTagName('Period');
      Array.from(periods).forEach((period, index) => {
        const periodId = period.getAttribute('id') || String(index + 1);
        result.representations.push({
          id: `period-${periodId}`,
          bandwidth: '',
          codecs: '',
          mimeType: '',
          width: '',
          height: '',
          template: `Period ${periodId} · start ${period.getAttribute('start') || 'PT0S'} · no representations`,
          segmentCount: 0,
          urls: [],
          kind: 'period',
        });
      });
    }
    return result;
  }

  function clearDetails() {
    if (detailsWrap) detailsWrap.hidden = true;
    if (detailsEl) detailsEl.replaceChildren();
    if (segmentsWrap) segmentsWrap.hidden = true;
    if (segmentsEl) segmentsEl.replaceChildren();
  }

  function renderDetails(rows) {
    if (!detailsEl) return;
    detailsEl.replaceChildren();
    rows.forEach(([label, value]) => {
      const dt = document.createElement('dt');
      dt.textContent = label;
      const dd = document.createElement('dd');
      dd.textContent = value;
      detailsEl.append(dt, dd);
    });
    if (detailsWrap) detailsWrap.hidden = rows.length === 0;
  }

  function renderSegments(title, items) {
    if (!segmentsEl) return;
    segmentsEl.replaceChildren();
    if (segmentsTitle) segmentsTitle.textContent = title;
    items.forEach((item) => {
      const li = document.createElement('li');
      const main = document.createElement('span');
      main.textContent = item.label;
      li.append(main);
      if (item.meta) {
        const meta = document.createElement('small');
        meta.textContent = item.meta;
        li.append(meta);
      }
      segmentsEl.append(li);
    });
    if (segmentsWrap) segmentsWrap.hidden = items.length === 0;
  }

  function summarizeHls(parsed) {
    if (parsed.manifestType === 'master') {
      const rows = [
        ['Manifest type', 'Master playlist (#EXT-X-STREAM-INF)'],
        ['Variant streams', String(parsed.variants.length)],
      ];
      renderDetails(rows);
      const items = parsed.variants.slice(0, 24).map((variant) => ({
        label: `${variant.name || 'variant'} → ${variant.url || '—'}`,
        meta: [variant.resolution || 'resolution —', variant.bandwidth ? `${Math.round(Number(variant.bandwidth) / 1000)} kbps` : '', variant.codecs || ''].filter(Boolean).join(' · '),
      }));
      renderSegments('Variant streams', items);
      return `${parsed.variants.length} variant stream${parsed.variants.length === 1 ? '' : 's'}`;
    }
    const rows = [
      ['Manifest type', parsed.endList ? 'VOD media playlist (#EXT-X-ENDLIST)' : 'Live / event media playlist'],
      ['Segments', String(parsed.segments.length)],
      ['Total duration', formatDuration(parsed.totalDuration)],
      ['Target duration', parsed.targetDuration ? `${parsed.targetDuration}s` : '—'],
      ['Encryption', parsed.encrypted ? 'encrypted (#EXT-X-KEY)' : 'none / clear'],
    ];
    renderDetails(rows);
    const items = parsed.segments.slice(0, 24).map((segment, index) => ({
      label: `#${index + 1} ${segment.url}`,
      meta: segment.duration ? formatDuration(segment.duration) : '',
    }));
    renderSegments('Segments', items);
    return `${parsed.segments.length} segment${parsed.segments.length === 1 ? '' : 's'}, ${formatDuration(parsed.totalDuration)}`;
  }

  function summarizeDash(parsed) {
    const rows = [
      ['Manifest type', parsed.type === 'dynamic' ? 'dynamic (live)' : (parsed.type || 'static')],
      ['Duration', parsed.duration || '—'],
      ['Min buffer time', parsed.minBufferTime || '—'],
      ['Profiles', parsed.profiles || '—'],
      ['Representations / Periods', String(parsed.representations.length)],
    ];
    renderDetails(rows);
    let items = parsed.segments.slice(0, 24).map((segment, index) => ({
      label: `#${index + 1} [rep ${segment.representation}] ${segment.url}`,
    }));
    if (items.length === 0) {
      items = parsed.representations.slice(0, 24).map((rep) => ({
        label: `${rep.kind === 'period' ? rep.id : `Representation ${rep.id}`}${rep.bandwidth ? ` · ${Math.round(Number(rep.bandwidth) / 1000)} kbps` : ''}`,
        meta: [rep.codecs || '', rep.width && rep.height ? `${rep.width}x${rep.height}` : '', rep.template || 'no SegmentTemplate'].filter(Boolean).join(' · '),
      }));
    }
    renderSegments('Representations / segments', items);
    const segmentText = parsed.segments.length > 0 ? `, ${parsed.segments.length} segment sample${parsed.segments.length === 1 ? '' : 's'}` : '';
    return `${parsed.representations.length} representation${parsed.representations.length === 1 ? '' : 's'}${segmentText}`;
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
    clearDetails();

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
    try {
      const response = await fetch(stream, { cache: 'no-store' });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      manifestText = await response.text();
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

    const parsed = kind === 'dash' ? parseDash(manifestText) : parseHls(manifestText);
    let summary = '';
    let hasPlayableStructure = false;
    if (kind === 'dash') {
      if (parsed.error) {
        setStatus(`Fetched ${stream}, but the MPD could not be parsed: ${parsed.error}.`, 'bad');
        setState('parse error', 'bad');
        setFallback('The DASH manifest was fetched but could not be parsed as XML MPD. The raw manifest text is shown below.');
        return;
      }
      hasPlayableStructure = parsed.representations.length > 0;
      summary = summarizeDash(parsed);
    } else {
      hasPlayableStructure = parsed.manifestType === 'master' ? parsed.variants.length > 0 : parsed.segments.length > 0;
      summary = summarizeHls(parsed);
    }

    if (!hasPlayableStructure) {
      setStatus(`Manifest fetched (${manifestText.length} bytes) and parsed, but no ${kind === 'dash' ? 'representations or periods' : 'segments or variant streams'} were found (${summary}).`, 'bad');
      setState('parsed · empty', 'bad');
      setFallback(`The ${config.label} manifest was fetched but contains no media segments or variant streams. It may be an incomplete or placeholder manifest — the manifest text and parsed details are shown below.`);
      return;
    }

    if (!video) {
      setStatus(`Manifest fetched and parsed (${summary}), but the video element is missing.`, 'bad');
      setState('parsed', '');
      return;
    }

    if (!nativePlaybackSupported()) {
      setStatus(`Manifest fetched and parsed: ${summary}. Native ${config.label} playback is not available in this browser; details and the segment list are shown below.`, 'ok');
      setState('manifest parsed', 'ok');
      setFallback(`This browser cannot play ${config.label} natively. The manifest was fetched and parsed (${summary}); the details, segment/variant list and raw manifest are shown below. Use a browser or player with native ${config.label} support for live playback — no external player library is loaded.`);
      return;
    }

    video.addEventListener('error', () => {
      setStatus(`Playback error while loading ${stream}. The manifest was fetched and parsed (${summary}); segments may be placeholders.`, 'bad');
      setState('playback error', 'bad');
    }, { once: true });
    video.src = stream;
    try {
      await video.play();
    } catch (_) {
      // Autoplay may be blocked; the controls remain usable.
    }
    setStatus(`${config.label} manifest loaded into the native player (${summary}).`, 'ok');
    setState('playable', 'ok');
    setFallback(`If playback does not start, confirm the segments listed below exist and press play on the video element.`);
  }

  if (reloadBtn) reloadBtn.addEventListener('click', load);
  load();
})();
