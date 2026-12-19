/* OpenCapture Stream — standalone HLS / MPEG-DASH preview pages.
 * Same-origin only: the manifest comes from ?stream=<same-origin path>.
 * No external player libraries or external network resources. Manifest parsing
 * lives in /ui/preview-parse.js (OCPreviewParse), which covers HLS variants +
 * EXT-X-MEDIA alternate renditions/media segments and DASH MPDs with BaseURL,
 * SegmentTemplate/Timeline, SegmentList, SegmentBase, multi-Period timelines
 * and ContentProtection (DRM) detection. When the browser has native HLS/DASH
 * playback the manifest is also loaded into the video element; otherwise the
 * page shows parsed details, variant/segment/period lists and raw manifest
 * text with a clear fallback message.
 */
(() => {
  'use strict';

  const kind = document.body.dataset.previewKind === 'dash' ? 'dash' : 'hls';
  const parser = (typeof globalThis !== 'undefined' && globalThis.OCPreviewParse) || null;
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
    return video.canPlayType(config.mime) !== '' || video.canPlayType('video/mp4') !== '';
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
        const small = document.createElement('small');
        small.textContent = item.meta;
        li.append(small);
      }
      segmentsEl.append(li);
    });
    if (segmentsWrap) segmentsWrap.hidden = items.length === 0;
  }

  function summarizeHls(parsed) {
    const media = Array.isArray(parsed.media) ? parsed.media : [];
    if (parsed.manifestType === 'master') {
      const rows = [
        ['Manifest type', 'Master playlist (#EXT-X-STREAM-INF)'],
        ['Variant streams', String(parsed.variants.length)],
        ['Alternate renditions', String(media.length)],
      ];
      if (media.length) {
        rows.push(['Rendition types', Array.from(new Set(media.map((m) => m.type || 'unknown'))).join(', ')]);
      }
      renderDetails(rows);
      const items = parsed.variants.slice(0, 24).map((variant) => ({
        label: `${variant.iFrameOnly ? '[I-frame] ' : ''}${variant.name || 'variant'} → ${variant.url || '—'}`,
        meta: [
          variant.resolution || 'resolution —',
          variant.bandwidth ? `${Math.round(Number(variant.bandwidth) / 1000)} kbps` : '',
          variant.codecs || '',
          variant.frameRate ? `${variant.frameRate} fps` : '',
        ].filter(Boolean).join(' · '),
      }));
      media.slice(0, 24).forEach((entry) => {
        const flags = [];
        if (entry.isDefault) flags.push('default');
        if (entry.autoSelect) flags.push('auto-select');
        if (entry.forced) flags.push('forced');
        if (entry.instreamId) flags.push(entry.instreamId);
        items.push({
          label: `[${entry.type || 'MEDIA'}] ${entry.name || entry.groupId || 'rendition'} → ${entry.uri || 'embedded (no URI)'}`,
          meta: [
            entry.groupId ? `group ${entry.groupId}` : '',
            entry.language || '',
            entry.characteristics || '',
            flags.join(', '),
          ].filter(Boolean).join(' · '),
        });
      });
      renderSegments('Variant streams / alternate renditions', items);
      return `${parsed.variants.length} variant${parsed.variants.length === 1 ? '' : 's'}${media.length ? `, ${media.length} alternate rendition${media.length === 1 ? '' : 's'}` : ''}`;
    }
    const rows = [
      ['Manifest type', parsed.endList ? 'VOD media playlist (#EXT-X-ENDLIST)' : (parsed.playlistType === 'EVENT' ? 'Event media playlist' : 'Live media playlist')],
      ['Segments', String(parsed.segments.length)],
      ['Total duration', formatDuration(parsed.totalDuration)],
      ['Target duration', parsed.targetDuration ? `${parsed.targetDuration}s` : '—'],
      ['Encryption', parsed.encrypted ? 'encrypted (#EXT-X-KEY)' : 'none / clear'],
    ];
    if (parsed.playlistType) rows.splice(1, 0, ['Playlist type', parsed.playlistType]);
    renderDetails(rows);
    const items = parsed.segments.slice(0, 24).map((segment, index) => ({
      label: `#${index + 1} ${segment.url}`,
      meta: segment.duration ? formatDuration(segment.duration) : '',
    }));
    renderSegments('Segments', items);
    return `${parsed.segments.length} segment${parsed.segments.length === 1 ? '' : 's'}, ${formatDuration(parsed.totalDuration)}`;
  }

  function summarizeDash(parsed) {
    const drm = Array.isArray(parsed.drm) ? parsed.drm : [];
    const drmSchemes = Array.from(new Set(drm.map((entry) => entry.schemeIdUri)));
    const periods = Array.isArray(parsed.periods) ? parsed.periods : [];
    const rows = [
      ['Manifest type', parsed.type === 'dynamic' ? 'dynamic (live)' : (parsed.type || 'static')],
      ['Duration', parsed.duration || '—'],
      ['Min buffer time', parsed.minBufferTime || '—'],
      ['Periods', String(periods.length)],
      ['Representations', String(parsed.representations.length)],
      ['Profiles', parsed.profiles || '—'],
      ['DRM / ContentProtection', drm.length ? `detected: ${drm.length} element${drm.length === 1 ? '' : 's'} (${drmSchemes.join(', ')}${drm.some((d) => d.keyId) ? '; default_KID present' : ''})` : 'none detected'],
    ];
    if (parsed.baseUrls && parsed.baseUrls.length) {
      rows.push(['MPD BaseURL', parsed.baseUrls.slice(0, 2).join(' , ')]);
    }
    const periodList = periods.map((period) => `${period.id}${period.start ? '@' + period.start : ''}${period.representations ? ` (${period.representations} rep${period.representations === 1 ? '' : 's'})` : ''}`);
    if (periodList.length) rows.push(['Period timeline', periodList.join(' → ').slice(0, 240)]);
    if (parsed.segmentLists && parsed.segmentLists.length) {
      rows.push(['SegmentList', `${parsed.segmentLists.length} list${parsed.segmentLists.length === 1 ? '' : 's'} (${parsed.segmentLists[0].count} SegmentURL, duration ${parsed.segmentLists[0].duration || '—'}/${parsed.segmentLists[0].timescale || '1'})`]);
    }
    if (parsed.segmentBases && parsed.segmentBases.length) {
      rows.push(['SegmentBase', `${parsed.segmentBases.length} base${parsed.segmentBases.length === 1 ? '' : 's'} (indexRange ${parsed.segmentBases[0].indexRange || '—'}, init ${parsed.segmentBases[0].initialization || '—'})`]);
    }
    renderDetails(rows);
    let items = parsed.segments.slice(0, 30).map((segment, index) => ({
      label: `#${index + 1} [${segment.periodId} · ${segment.representationId}] ${segment.url}`,
      meta: segment.kind === 'init' ? 'initialization' : (segment.kind === 'base' ? 'base resource' : 'media segment'),
    }));
    if (items.length === 0) {
      items = parsed.representations.slice(0, 24).map((rep) => ({
        label: `Representation ${rep.id}${rep.bandwidth ? ` · ${Math.round(Number(rep.bandwidth) / 1000)} kbps` : ''} [period ${rep.periodId}]`,
        meta: [
          rep.codecs || '',
          rep.width && rep.height ? `${rep.width}x${rep.height}` : '',
          rep.mimeType || rep.contentType || '',
          rep.segmentKind === 'template' && !rep.segmentCount ? 'template without media timeline' : rep.template || (rep.segmentKind !== 'none' ? rep.segmentKind : ''),
        ].filter(Boolean).join(' · '),
      }));
    }
    if (items.length === 0 && periods.length) {
      items = periods.map((period) => ({
        label: `Period ${period.id} · start ${period.start || '—'}`,
        meta: `duration ${period.duration || '—'} · ${period.representations} representation(s)`,
      }));
    }
    renderSegments('Representations / segments', items);
    const segmentText = parsed.segments.length > 0 ? `, ${parsed.segments.length} segment sample${parsed.segments.length === 1 ? '' : 's'}` : '';
    const drmText = drm.length > 0 ? `, DRM detected (${drmSchemes.length} scheme${drmSchemes.length === 1 ? '' : 's'})` : '';
    return `${parsed.representations.length} representation${parsed.representations.length === 1 ? '' : 's'} across ${periods.length} period${periods.length === 1 ? '' : 's'}${segmentText}${drmText}`;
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
    if (!parser) {
      setStatus('Manifest parser script (/ui/preview-parse.js) is not loaded.', 'bad');
      setState('parser missing', 'bad');
      setFallback('The shared manifest parser /ui/preview-parse.js could not be loaded from this same-origin server.');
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
      setFallback(`Could not load ${stream}. Materialize the package or start the channel first, or check the ?stream= path.`);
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

    const parsed = kind === 'dash' ? parser.parseDash(manifestText) : parser.parseHls(manifestText);
    let summary = '';
    let hasPlayableStructure = false;
    if (kind === 'dash') {
      if (parsed.error) {
        setStatus(`Fetched ${stream}, but the MPD could not be parsed: ${parsed.error}.`, 'bad');
        setState('parse error', 'bad');
        setFallback('The DASH manifest was fetched but could not be parsed as XML MPD. The raw manifest text is shown below.');
        return;
      }
      hasPlayableStructure = parsed.representations.length > 0 || parsed.periods.length > 0;
      summary = summarizeDash(parsed);
    } else {
      hasPlayableStructure = parsed.manifestType === 'master'
        ? (parsed.variants.length > 0 || (parsed.media || []).some((m) => m.uri))
        : parsed.segments.length > 0;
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
      setFallback(`This browser cannot play ${config.label} natively. The manifest was fetched and parsed (${summary}); the details, segment/variant/period list and raw manifest are shown below. Use a browser or player with native ${config.label} support for live playback — no external player library is loaded.`);
      return;
    }

    video.addEventListener('error', () => {
      setStatus(`Playback error while loading ${stream}. The manifest was fetched and parsed (${summary}); segments may be placeholders or use codecs this browser cannot decode.`, 'bad');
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
    setFallback('If playback does not start, confirm the segments listed below exist and press play on the video element.');
  }

  if (reloadBtn) reloadBtn.addEventListener('click', load);
  load();
})();
